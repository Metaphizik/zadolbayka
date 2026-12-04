use serde::{Deserialize, Serialize};

const FILE: &str = "settings.json";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Zadolbayka";

#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default = "default_size")]
    pub badge_size: f32,
    #[serde(default = "default_true")]
    pub autostart: bool,
    /// Время таймера под кругом (true) или внутри круга (false).
    #[serde(default = "default_true")]
    pub time_under: bool,
    /// Enter в поле «что сделал» сохраняет запись (Shift+Enter — новая строка).
    /// Если false — наоборот.
    #[serde(default = "default_true")]
    pub enter_saves: bool,
    /// Путь к JSON-файлу мини-CRM «Канбан клиентов».
    #[serde(default)]
    pub crm_path: Option<String>,
    /// Путь к странице канбана (HTML), которую отдаёт встроенный сервер.
    #[serde(default)]
    pub html_path: Option<String>,
    /// Показывать сверху над кругляшом сумму записанных часов.
    #[serde(default = "default_true")]
    pub sum_show: bool,
    /// Что суммировать: "day" — за сегодня, "since" — с даты sum_since по сейчас.
    #[serde(default = "default_day")]
    pub sum_mode: String,
    /// Начало периода для sum_mode = "since" (ГГГГ-ММ-ДД).
    #[serde(default)]
    pub sum_since: String,
    /// Спрашивать «что делал» каждые N минут без записей. 0 — не спрашивать.
    #[serde(default)]
    pub remind_minutes: u32,
    /// Пока не отписался — прыгать плашкой в центр экрана.
    #[serde(default = "default_true")]
    pub jump_center: bool,
    /// Через сколько секунд прыгать (по умолчанию 15).
    #[serde(default = "default_jump_secs")]
    pub jump_secs: u32,
    /// Не прыгать, когда микрофон занят (идёт созвон).
    #[serde(default = "default_true")]
    pub jump_skip_mic: bool,
    /// План на месяц, часов (0 — план не задан).
    #[serde(default)]
    pub plan_hours: i64,
    /// Рисовать на кругляше дугу к плану месяца.
    #[serde(default = "default_true")]
    pub plan_arc: bool,
    /// Значок у задач, созданных автоматически из записи.
    #[serde(default = "default_auto_icon")]
    pub auto_icon: String,
    /// Размер окна формы записи (пиксели) — возвращаем тот, до которого тянули.
    #[serde(default = "default_panel_w")]
    pub panel_w: f32,
    #[serde(default = "default_panel_h")]
    pub panel_h: f32,
    /// Где стоял кругляш по горизонтали (-1 — ещё не запоминали).
    #[serde(default = "default_pos")]
    pub pos_x: i32,
    /// Где стоял кругляш по вертикали (-1 — ещё не запоминали).
    #[serde(default = "default_pos")]
    pub pos_y: i32,
}

fn default_pos() -> i32 {
    -1
}

fn default_auto_icon() -> String {
    "🕳️".to_string()
}

fn default_day() -> String {
    "day".to_string()
}

fn default_jump_secs() -> u32 {
    15
}

fn default_panel_w() -> f32 {
    380.0
}

fn default_panel_h() -> f32 {
    540.0
}

fn default_size() -> f32 {
    96.0
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            avatar: None,
            badge_size: 96.0,
            autostart: true,
            time_under: true,
            enter_saves: true,
            crm_path: None,
            html_path: None,
            sum_show: true,
            sum_mode: default_day(),
            sum_since: String::new(),
            remind_minutes: 0,
            jump_center: true,
            jump_secs: 15,
            jump_skip_mic: true,
            plan_hours: 0,
            plan_arc: true,
            auto_icon: default_auto_icon(),
            panel_w: default_panel_w(),
            panel_h: default_panel_h(),
            pos_x: -1,
            pos_y: -1,
        }
    }
}

impl Settings {
    /// Файл настроек лежит рядом с EXE — автозапуск может дать другой текущий каталог.
    fn path() -> std::path::PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(FILE)))
            .unwrap_or_else(|| std::path::PathBuf::from(FILE))
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), t);
        }
    }

    /// Прописывает или убирает автозапуск в HKCU. Ошибки не критичны.
    pub fn apply_autostart(&self) -> Result<(), String> {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(RUN_KEY)
            .map_err(|e| format!("нет доступа к реестру: {e}"))?;

        if self.autostart {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let path = exe.to_string_lossy().to_string();
            key.set_value(RUN_NAME, &path)
                .map_err(|e| format!("не записалось в реестр: {e}"))
        } else {
            let _ = key.delete_value(RUN_NAME);
            Ok(())
        }
    }
}
