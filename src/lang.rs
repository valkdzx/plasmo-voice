// Russian, when the game is in Russian: every line the player reads, by its English. The key
// names in Options > Controls are in `assets/proximity_voice/lang/`.

use std::sync::atomic::{AtomicBool, Ordering};

static IN_RUSSIAN: AtomicBool = AtomicBool::new(false);

const RUSSIAN: &[(&str, &str)] = &[
    ("Devices", "Устройства"),
    ("Volume", "Громкость"),
    ("Activations", "Активации"),
    ("Overlay", "Оверлей"),
    ("Advanced", "Продвинутые"),
    ("Keys", "Клавиши"),
    ("Microphone", "Микрофон"),
    ("Activation threshold", "Порог активации"),
    ("Microphone volume", "Громкость микрофона"),
    ("Disable input device", "Отключить устройство ввода"),
    ("Output device", "Устройство вывода"),
    ("Voice chat volume", "Громкость голосового чата"),
    ("Blocks muffle voices", "Заглушение через блоки"),
    ("Source volume", "Громкость источников"),
    ("Player volume", "Громкость игроков"),
    ("Search", "Поиск"),
    ("No voice server here", "Здесь нет голосового сервера"),
    ("Activation type", "Тип активации"),
    ("Key toggles", "Кнопка переключения"),
    ("Distance", "Дистанция"),
    ("Enable overlay", "Включить оверлей"),
    ("Overlay position", "Расположение оверлея"),
    ("Who is speaking", "Кто говорит"),
    ("Entity icons", "Иконки энтити"),
    ("Marks over heads", "Значки над головами"),
    ("Microphone filters", "Фильтры микрофона"),
    ("Noise gate", "Шумовой гейт"),
    ("Noise gate level", "Порог шумового гейта"),
    ("Compressor", "Компрессор"),
    ("Limiter", "Лимитер"),
    ("Sound", "Звук"),
    ("Show icons", "Показывать иконки"),
    ("Activation icon", "Иконка активации"),
    ("Exponential distance falloff", "Экспоненциальное затухание"),
    ("Directional sound (left/right)", "Направленный звук (лево/право)"),
    ("General", "Основные"),
    ("Talk", "Говорить"),
    ("Proximity: push to talk", "Локальный: нажать и говорить"),
    ("System default", "По умолчанию"),
    ("On", "Вкл"),
    ("Off", "Выкл"),
    ("None", "Нет"),
    ("Mouse", "Мышь"),
    ("Push to talk", "Нажать и говорить"),
    ("Voice", "Голос"),
    ("As proximity", "Как локальный"),
    ("Top left", "Слева сверху"),
    ("Top right", "Справа сверху"),
    ("Bottom left", "Слева снизу"),
    ("Bottom right", "Справа снизу"),
    ("Voice chat off", "Голосовой чат выключен"),
    ("Microphone muted", "Микрофон выключен"),
    ("Blocks muffle voices: on", "Заглушение через блоки: вкл"),
    ("Blocks muffle voices: off", "Заглушение через блоки: выкл"),
    ("Microphone on", "Микрофон включён"),
    ("Voice chat off: you hear nobody and send nothing", "Голосовой чат выключен: вы никого не слышите и ничего не передаёте"),
    ("Voice chat on", "Голосовой чат включён"),
    ("Voice chat: this server has no Plasmo Voice", "Голосовой чат: на этом сервере нет Plasmo Voice"),
    ("Voice chat", "Голосовой чат"),
    ("Voice menu", "Меню голоса"),
    ("Mute microphone", "Выключить микрофон"),
    ("Voice chat on/off", "Вкл/выкл голосовой чат"),
    ("Proximity distance up", "Увеличить дистанцию"),
    ("Proximity distance down", "Уменьшить дистанцию"),
    ("Blocks muffle voices on/off", "Вкл/выкл заглушение через блоки"),
    ("Voice chat: couldn't read the server's voice key", "Голосовой чат: не удалось прочитать ключ голосового сервера"),
    ("Voice debug: no voice server here", "Отладка голоса: здесь нет голосового сервера"),
    ("connecting", "подключение"),
    ("no connection", "нет соединения"),
    ("connected", "подключено"),
    ("mic", "микрофон"),
    ("speakers", "динамики"),
    ("Menu", "Меню"),
    ("muted for you", "заглушён для вас"),
    ("unmuted", "снова слышен"),
    ("No player with voice chat:", "Нет игрока с голосовым чатом:"),
];

/// Follow the game's language (`ru_ru`).
pub(crate) fn set_language(language: &str) {
    IN_RUSSIAN.store(language.starts_with("ru"), Ordering::Relaxed);
}

/// `s` in the game's language (Russian or English).
pub(crate) fn tr(s: &str) -> String {
    if IN_RUSSIAN.load(Ordering::Relaxed)
        && let Some((_, ru)) = RUSSIAN.iter().find(|(en, _)| *en == s)
    {
        return ru.to_string();
    }
    s.to_string()
}
