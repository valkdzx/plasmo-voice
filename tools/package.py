"""Package the mod as a native .hmod: the project's flat layout, as the launcher reads it.

    python tools/package.py            # dist/proximity_voice-<version>.hmod

The archive holds horizon-mod.toml (the only manifest: id, version, [native] pins), icon.png,
Cargo.toml and Cargo.lock (the registry pins, a subgraph of the pinned Horizon's own lock), the
sources under src/ (the mod crate and the engine crate in src/engine, .rs and .toml only),
assets/, README and LICENSE. No build output, no .horizon/ SDK copy: the launcher builds the crate
against its own copy of the pinned build.
"""
import hashlib
import json
import re
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def text(path: Path) -> bytes:
    return path.read_bytes().replace(b"\r\n", b"\n")


def main():
    manifest = tomllib.loads((ROOT / "horizon-mod.toml").read_text(encoding="utf-8"))
    mod_id, version = manifest["id"], manifest["version"]
    native = manifest.get("native", {})
    for key in ("horizon", "mixins"):
        if not re.fullmatch(r"[0-9a-f]{40}", native.get(key, "")):
            sys.exit(f"horizon-mod.toml: [native] {key} must be a 40-character lowercase commit")
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    if cargo["package"]["version"] != version:
        sys.exit(f"Cargo.toml's version {cargo['package']['version']} isn't horizon-mod.toml's {version}")
    for crate in [ROOT / "Cargo.toml", *ROOT.glob("src/**/Cargo.toml")]:
        if "features" in tomllib.loads(crate.read_text(encoding="utf-8")):
            sys.exit(f"{crate.relative_to(ROOT)}: a native mod's crates may not declare [features]")
    if (ROOT / "build.rs").exists():
        sys.exit("build.rs: a native mod has no build script")

    files = {
        "horizon-mod.toml": text(ROOT / "horizon-mod.toml"),
        "Cargo.toml": text(ROOT / "Cargo.toml"),
        "Cargo.lock": text(ROOT / "Cargo.lock"),
    }
    if (ROOT / "icon.png").is_file():
        files["icon.png"] = (ROOT / "icon.png").read_bytes()
    for name in ("README.md", "LICENSE", "COPYING", "NOTICE"):
        if (ROOT / name).is_file():
            files[name] = text(ROOT / name)
    for path in sorted((ROOT / "src").rglob("*")):
        relative = path.relative_to(ROOT)
        if "target" in relative.parts or not path.is_file():
            continue
        if path.name == "Cargo.lock":
            sys.exit(f"{relative}: only the root Cargo.lock pins registry crates")
        if path.suffix in (".rs", ".toml"):
            files[relative.as_posix()] = text(path)
    for path in sorted((ROOT / "assets").rglob("*")):
        if path.is_file():
            relative = path.relative_to(ROOT).as_posix()
            if not relative.startswith(f"assets/{mod_id}/"):
                sys.exit(f"{relative}: assets go under assets/{mod_id}/")
            files[relative] = text(path) if path.suffix == ".json" else path.read_bytes()

    out = ROOT / "dist" / f"{mod_id}-{version}.hmod"
    out.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in sorted(files.items()):
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o100644 << 16
            archive.writestr(info, content)
    print(json.dumps({"file": str(out), "files": len(files), "size": out.stat().st_size,
                      "sha256": hashlib.sha256(out.read_bytes()).hexdigest()}, indent=2))


if __name__ == "__main__":
    main()
