//! The client's RSA key pair: Plasmo Voice's server encrypts the voice key with its public half
//! (RSA/ECB/PKCS1Padding, 2048 bits, as Plasmo Voice's own client makes).
//!
//! Taken from Horizon's `horizon-protocol/src/rsa.rs` (LGPL-3.0-or-later), cut down to what the
//! voice key needs: key generation, the public key's DER and PKCS#1 v1.5 decryption. A mod sees
//! only Horizon's mod API, not its protocol crate, so the code lives here. Modular
//! exponentiation uses Montgomery multiplication on 32-bit limbs.

/// A non-negative integer, little-endian 32-bit limbs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Big(Vec<u32>);

impl Big {
    /// No branch on the bytes: a private exponent goes through here on every decryption.
    fn from_be_bytes(bytes: &[u8], limbs: usize) -> Self {
        let mut v = vec![0u32; limbs];
        for (i, b) in bytes.iter().rev().enumerate() {
            v[i / 4] |= u32::from(*b) << (8 * (i % 4));
        }
        Self(v)
    }
    fn to_be_bytes(&self, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        for i in 0..len.min(self.0.len() * 4) {
            out[len - 1 - i] = (self.0[i / 4] >> (8 * (i % 4))) as u8;
        }
        out
    }
    fn bits(&self) -> usize {
        self.0.iter().rposition(|&l| l != 0).map_or(0, |i| i * 32 + 32 - self.0[i].leading_zeros() as usize)
    }
    fn bit(&self, i: usize) -> bool {
        self.0[i / 32] >> (i % 32) & 1 == 1
    }
    fn ge(&self, other: &Self) -> bool {
        for (a, b) in self.0.iter().rev().zip(other.0.iter().rev()) {
            if a != b {
                return a > b;
            }
        }
        true
    }
    /// self · other, as many limbs as both together.
    fn mul(&self, other: &Self) -> Self {
        let mut out = vec![0u32; self.0.len() + other.0.len()];
        for (i, &a) in self.0.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in other.0.iter().enumerate() {
                let t = u64::from(out[i + j]) + u64::from(a) * u64::from(b) + carry;
                out[i + j] = t as u32;
                carry = t >> 32;
            }
            out[i + other.0.len()] = carry as u32;
        }
        Self(out)
    }
    /// self · m + a, one limb longer.
    fn mul_small_add(&self, m: u32, a: u32) -> Self {
        let mut out = Vec::with_capacity(self.0.len() + 1);
        let mut carry = u64::from(a);
        for &l in &self.0 {
            let t = u64::from(l) * u64::from(m) + carry;
            out.push(t as u32);
            carry = t >> 32;
        }
        out.push(carry as u32);
        Self(out)
    }
    /// (self / d, self mod d).
    fn div_small(&self, d: u32) -> (Self, u32) {
        let mut out = vec![0u32; self.0.len()];
        let mut rem = 0u64;
        for i in (0..self.0.len()).rev() {
            let t = rem << 32 | u64::from(self.0[i]);
            out[i] = (t / u64::from(d)) as u32;
            rem = t % u64::from(d);
        }
        (Self(out), rem as u32)
    }
    fn is_one(&self) -> bool {
        self.0.first() == Some(&1) && self.0[1..].iter().all(|&l| l == 0)
    }
    /// self − other over self's limbs (modulo 2^(32·limbs)), and the final borrow: 1 when
    /// self < other. No branch on the values.
    fn sub_with_borrow(&self, other: &Self) -> (Self, u32) {
        let mut out = vec![0u32; self.0.len()];
        let mut borrow = 0u64;
        for (o, (a, b)) in out.iter_mut().zip(self.0.iter().zip(&other.0)) {
            let d = u64::from(*a).wrapping_sub(u64::from(*b)).wrapping_sub(borrow);
            *o = d as u32;
            borrow = d >> 63;
        }
        (Self(out), borrow as u32)
    }
    /// self = other where `mask` is all ones, unchanged where it is 0; no branch on `mask`.
    fn select(&mut self, other: &Self, mask: u32) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a ^= mask & (*a ^ *b);
        }
    }
    fn sub_assign(&mut self, other: &Self) {
        let mut borrow = 0i64;
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            let d = i64::from(*a) - i64::from(*b) - borrow;
            borrow = i64::from(d < 0);
            *a = d.rem_euclid(1 << 32) as u32;
        }
    }
}

/// Montgomery arithmetic modulo an odd `n`.
struct Mont {
    n: Big,
    /// -n⁻¹ mod 2³².
    n0: u32,
    /// R² mod n, R = 2^(32·limbs).
    r2: Big,
}

impl Mont {
    fn new(n: Big) -> Self {
        let k = n.0.len();
        // Newton's iteration for n⁻¹ mod 2³².
        let mut inv = 1u32;
        for _ in 0..5 {
            inv = inv.wrapping_mul(2u32.wrapping_sub(n.0[0].wrapping_mul(inv)));
        }
        // R² mod n by doubling 1 2·32·k times.
        let mut r2 = Big(vec![0; k]);
        r2.0[0] = 1;
        for _ in 0..64 * k {
            let carry = r2.0[k - 1] >> 31;
            for i in (1..k).rev() {
                r2.0[i] = r2.0[i] << 1 | r2.0[i - 1] >> 31;
            }
            r2.0[0] <<= 1;
            if carry == 1 || r2.ge(&n) {
                r2.sub_assign(&n);
            }
        }
        Self { n0: inv.wrapping_neg(), n, r2 }
    }
    /// a·b·R⁻¹ mod n (CIOS).
    fn mul(&self, a: &Big, b: &Big) -> Big {
        let k = self.n.0.len();
        let mut t = vec![0u32; k + 2];
        for i in 0..k {
            let mut carry = 0u64;
            for j in 0..k {
                let s = u64::from(t[j]) + u64::from(a.0[j]) * u64::from(b.0[i]) + carry;
                t[j] = s as u32;
                carry = s >> 32;
            }
            let s = u64::from(t[k]) + carry;
            t[k] = s as u32;
            t[k + 1] = (s >> 32) as u32;
            let m = t[0].wrapping_mul(self.n0);
            let mut carry = (u64::from(t[0]) + u64::from(m) * u64::from(self.n.0[0])) >> 32;
            for j in 1..k {
                let s = u64::from(t[j]) + u64::from(m) * u64::from(self.n.0[j]) + carry;
                t[j - 1] = s as u32;
                carry = s >> 32;
            }
            let s = u64::from(t[k]) + carry;
            t[k - 1] = s as u32;
            t[k] = t[k + 1] + (s >> 32) as u32;
        }
        // t < 2n: subtract n when t ≥ n, chosen by a mask rather than a branch.
        let mut r = Big(t[..k].to_vec());
        let (reduced, borrow) = r.sub_with_borrow(&self.n);
        r.select(&reduced, 0u32.wrapping_sub(t[k] | (borrow ^ 1)));
        r
    }
    /// base^exp mod n for a secret `exp`: every bit costs a square and a multiply, so the time
    /// doesn't depend on the exponent.
    fn pow_secret(&self, base: &Big, exp: &Big) -> Big {
        let k = self.n.0.len();
        let mut one = Big(vec![0; k]);
        one.0[0] = 1;
        let b = self.mul(base, &self.r2);
        let mut x = self.mul(&one, &self.r2);
        for i in (0..exp.0.len() * 32).rev() {
            x = self.mul(&x, &x);
            let y = self.mul(&x, &b);
            x.select(&y, 0u32.wrapping_sub(u32::from(exp.bit(i))));
        }
        self.mul(&x, &one)
    }
    /// base^exp mod n, base < n, for a public `exp`.
    fn pow(&self, base: &Big, exp: &Big) -> Big {
        let k = self.n.0.len();
        let mut one = Big(vec![0; k]);
        one.0[0] = 1;
        let b = self.mul(base, &self.r2);
        let mut x = self.mul(&one, &self.r2);
        for i in (0..exp.bits()).rev() {
            x = self.mul(&x, &x);
            if exp.bit(i) {
                x = self.mul(&x, &b);
            }
        }
        self.mul(&x, &one)
    }
}

/// The DER of OID 1.2.840.113549.1.1.1 (rsaEncryption).
const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

fn strip(int: &[u8]) -> Vec<u8> {
    let start = int.iter().position(|&b| b != 0).unwrap_or(int.len());
    int[start..].to_vec()
}

/// Small odd primes for sieving prime candidates.
const SMALL_PRIMES: [u32; 53] = [
    3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97, 101, 103, 107, 109,
    113, 127, 131, 137, 139, 149, 151, 157, 163, 167, 173, 179, 181, 191, 193, 197, 199, 211, 223, 227, 229, 233, 239,
    241, 251,
];
/// Miller-Rabin rounds: a composite passes all of them with odds below 2⁻⁸⁰.
const ROUNDS: usize = 40;
const E: u32 = 65537;

fn random(bytes: &mut [u8]) -> Result<(), String> {
    getrandom::getrandom(bytes).map_err(|e| format!("no randomness: {e}"))
}

/// A random odd number of `limbs` limbs with its two top bits set, so two of them multiply to
/// exactly twice the bits.
fn candidate(limbs: usize) -> Result<Big, String> {
    let mut bytes = vec![0u8; limbs * 4];
    random(&mut bytes)?;
    bytes[0] |= 0xC0;
    bytes[limbs * 4 - 1] |= 1;
    Ok(Big::from_be_bytes(&bytes, limbs))
}

/// Miller-Rabin with random bases.
fn probably_prime(p: &Big) -> Result<bool, String> {
    if SMALL_PRIMES.iter().any(|&q| p.div_small(q).1 == 0) {
        return Ok(false);
    }
    let k = p.0.len();
    let mont = Mont::new(p.clone());
    let mut p_minus_one = p.clone();
    p_minus_one.0[0] -= 1; // p is odd
    let s = (0..k * 32).find(|&i| p_minus_one.bit(i)).unwrap_or(0);
    // d = (p - 1) >> s
    let mut d = Big(vec![0; k]);
    for i in 0..k * 32 - s {
        if p_minus_one.bit(i + s) {
            d.0[i / 32] |= 1 << (i % 32);
        }
    }
    let mut two = Big(vec![0; k]);
    two.0[0] = 2;
    'rounds: for _ in 0..ROUNDS {
        // A random base in [2, p - 2].
        let mut a = candidate(k)?;
        a.0[k - 1] %= p.0[k - 1];
        if !a.ge(&two) || a.ge(&p_minus_one) {
            continue;
        }
        let mut x = mont.pow(&a, &d);
        if x.is_one() || x == p_minus_one {
            continue;
        }
        for _ in 1..s {
            x = mont.pow(&x, &two);
            if x == p_minus_one {
                continue 'rounds;
            }
            if x.is_one() {
                return Ok(false);
            }
        }
        return Ok(false);
    }
    Ok(true)
}

/// A prime of `limbs` limbs whose p - 1 is prime to E.
fn prime(limbs: usize) -> Result<Big, String> {
    loop {
        let p = candidate(limbs)?;
        if p.div_small(E).1 != 1 && probably_prime(&p)? {
            return Ok(p);
        }
    }
}

/// DER: a tag and its length, then the contents.
fn der_element(tag: u8, contents: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = contents.len();
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes: Vec<u8> = len.to_be_bytes().into_iter().skip_while(|&b| b == 0).collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend(bytes);
    }
    out.extend_from_slice(contents);
    out
}

/// A DER INTEGER from big-endian magnitude bytes (a leading zero keeps it positive).
fn der_integer(magnitude: &[u8]) -> Vec<u8> {
    let mut v = strip(magnitude);
    if v.first().is_none_or(|b| b & 0x80 != 0) {
        v.insert(0, 0);
    }
    der_element(0x02, &v)
}

/// A key pair: the modulus and the public exponent (big-endian, no leading zeros) and the
/// private exponent (big-endian, the modulus' length).
pub struct RsaPrivateKey {
    modulus: Vec<u8>,
    public_exponent: Vec<u8>,
    exponent: Vec<u8>,
}

impl std::fmt::Debug for RsaPrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RsaPrivateKey").field("bits", &(self.modulus.len() * 8)).finish_non_exhaustive()
    }
}

impl RsaPrivateKey {
    /// A new key pair with a `bits`-bit modulus (a multiple of 64) and public exponent 65537,
    /// as Java's RSA KeyPairGenerator makes.
    pub fn generate(bits: usize) -> Result<Self, String> {
        let limbs = bits / 64;
        let p = prime(limbs)?;
        let q = loop {
            let q = prime(limbs)?;
            if q != p {
                break q;
            }
        };
        let n = p.mul(&q);
        // d = (1 + k·φ) / E with k making it whole: k ≡ -φ⁻¹ (mod E).
        let (mut p1, mut q1) = (p, q);
        p1.0[0] -= 1;
        q1.0[0] -= 1;
        let phi = p1.mul(&q1);
        let r = u64::from(phi.div_small(E).1);
        let inverse =
            (1..u64::from(E)).find(|k| k * r % u64::from(E) == 1).ok_or("RSA key generation failed")?;
        let k = (u64::from(E) - inverse) as u32;
        let (d, rem) = phi.mul_small_add(k, 1).div_small(E);
        if rem != 0 {
            return Err("RSA key generation failed".into());
        }
        let size = bits / 8;
        Ok(Self { modulus: strip(&n.to_be_bytes(size)), public_exponent: strip(&E.to_be_bytes()), exponent: d.to_be_bytes(size) })
    }

    /// PublicKey.getEncoded: X.509 SubjectPublicKeyInfo.
    pub fn public_der(&self) -> Vec<u8> {
        let key = der_element(0x30, &[der_integer(&self.modulus), der_integer(&self.public_exponent)].concat());
        let algorithm = der_element(0x30, &[der_element(0x06, RSA_ENCRYPTION), vec![0x05, 0x00]].concat());
        let bits = der_element(0x03, &[&[0u8][..], &key].concat());
        der_element(0x30, &[algorithm, bits].concat())
    }

    /// RSAES-PKCS1-v1_5 decryption (RFC 8017 7.2.2), as `Cipher.getInstance("RSA")`.
    pub fn decrypt(&self, ciphertext: &[u8]) -> Option<Vec<u8>> {
        let k = self.modulus.len();
        // The modulus has no leading zero, so equal lengths compare as numbers.
        if ciphertext.len() != k || ciphertext >= self.modulus.as_slice() {
            return None;
        }
        let limbs = k.div_ceil(4);
        let mont = Mont::new(Big::from_be_bytes(&self.modulus, limbs));
        let block = mont
            .pow_secret(&Big::from_be_bytes(ciphertext, limbs), &Big::from_be_bytes(&self.exponent, limbs))
            .to_be_bytes(k);
        if block[0] != 0 || block[1] != 2 {
            return None;
        }
        let zero = block[2..].iter().position(|&b| b == 0)? + 2;
        if zero < 10 {
            return None;
        }
        Some(block[zero + 1..].to_vec())
    }

    /// RSAES-PKCS1-v1_5 encryption with this key's public half, for the tests.
    #[cfg(test)]
    fn encrypt(&self, message: &[u8]) -> Vec<u8> {
        let k = self.modulus.len();
        let mut block = vec![0u8; k];
        block[1] = 2;
        for b in &mut block[2..k - message.len() - 1] {
            *b = 0x5A;
        }
        block[k - message.len()..].copy_from_slice(message);
        let limbs = k.div_ceil(4);
        let mont = Mont::new(Big::from_be_bytes(&self.modulus, limbs));
        mont.pow(&Big::from_be_bytes(&block, limbs), &Big::from_be_bytes(&self.public_exponent, limbs)).to_be_bytes(k)
    }
}

impl crate::RsaKey for RsaPrivateKey {
    fn public_der(&self) -> Vec<u8> {
        RsaPrivateKey::public_der(self)
    }
    fn decrypt(&self, data: &[u8]) -> Option<Vec<u8>> {
        RsaPrivateKey::decrypt(self, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_key_decrypts_what_its_public_half_encrypts() {
        let key = RsaPrivateKey::generate(512).unwrap();
        assert_eq!(key.modulus.len(), 64);
        let secret = b"sixteen byte key";
        assert_eq!(key.decrypt(&key.encrypt(secret)).as_deref(), Some(&secret[..]));
        assert_eq!(key.decrypt(&[1, 2, 3]), None);
        let der = key.public_der();
        assert_eq!(der[0], 0x30);
        assert!(der.windows(RSA_ENCRYPTION.len()).any(|w| w == RSA_ENCRYPTION));
    }
}
