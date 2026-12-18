// MF Suporte: agenda da atualização automática (cartão "Atualizações" em Configurações → Geral).
//
// A tela grava as opções `mf-update-*` pelo caminho normal (`mainSetOption` -> IPC -> o processo
// `--server`, que roda como SYSTEM e é onde o atualizador vive); o serviço só LÊ daqui.
// Tudo que decide "quando verificar" é função pura (sem relógio, sem opção, sem rede), testada
// abaixo. Os horários são os do relógio LOCAL da máquina.
use chrono::{Datelike, Duration as ChronoDuration, Local, NaiveDateTime, TimeZone, Weekday};

pub(crate) const OPT_ON_BOOT: &str = "mf-update-on-boot";
pub(crate) const OPT_ON_OPEN: &str = "mf-update-on-open";
pub(crate) const OPT_DAILY: &str = "mf-update-daily";
pub(crate) const OPT_DAILY_TIME: &str = "mf-update-daily-time";
pub(crate) const OPT_WEEKLY: &str = "mf-update-weekly";
pub(crate) const OPT_WEEKLY_DAY: &str = "mf-update-weekly-day";
pub(crate) const OPT_WEEKLY_TIME: &str = "mf-update-weekly-time";
pub(crate) const OPT_MODE: &str = "mf-update-mode";
/// Gravada só pelo serviço: instante (segundos Unix) da última verificação concluída.
pub(crate) const OPT_LAST_CHECK: &str = "mf-update-last-check";
/// Gravada só pelo serviço: número da release nova achada no modo "mostrar aviso" (vazia = nada
/// pendente). A tela consulta e pergunta ao usuário.
pub(crate) const OPT_AVAILABLE: &str = "mf-update-available";
/// Gravada só pelo serviço: instante (segundos Unix) em que o aviso pendente apareceu pela
/// primeira vez (vazia = nada pendente).
pub(crate) const OPT_AVAILABLE_SINCE: &str = "mf-update-available-since";
/// Proteções (aprovadas pelo Matheus): sem checagem concluída há este tempo, verifica de
/// qualquer jeito; aviso de versão nova pendente há este tempo é instalado em silêncio.
pub(crate) const MAX_SECS_WITHOUT_UPDATE: i64 = 7 * 24 * 60 * 60;

/// Modo padrão de fábrica (confirmado pelo Matheus: atualizar em silêncio). Trocar só aqui.
pub(crate) const DEFAULT_MODE: UpdateMode = UpdateMode::Silent;
/// Horário padrão do gatilho diário e do semanal (hora, minuto).
pub(crate) const DEFAULT_TIME: (u32, u32) = (12, 0);
/// Dia padrão do gatilho semanal.
pub(crate) const DEFAULT_WEEKDAY: Weekday = Weekday::Mon;

/// Como a atualização acontece quando uma checagem automática acha versão nova.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateMode {
    /// O serviço baixa e instala sozinho.
    Silent,
    /// O serviço só avisa (grava `OPT_AVAILABLE`); quem instala é o usuário, pelo diálogo.
    Notify,
}

impl UpdateMode {
    pub(crate) fn from_option(value: &str) -> Self {
        match value.trim() {
            "silent" => UpdateMode::Silent,
            "notify" => UpdateMode::Notify,
            _ => DEFAULT_MODE,
        }
    }
}

/// Hora e minuto.
pub(crate) type TimeOfDay = (u32, u32);

/// Gatilhos já interpretados (valores ausentes ou inválidos viram o padrão).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Schedule {
    pub on_boot: bool,
    pub on_open: bool,
    pub daily: Option<TimeOfDay>,
    pub weekly: Option<(Weekday, TimeOfDay)>,
    pub mode: UpdateMode,
}

/// "Y" liga, "N" desliga; ausente ou qualquer outra coisa = `default`.
pub(crate) fn parse_flag(value: &str, default: bool) -> bool {
    match value.trim() {
        "Y" => true,
        "N" => false,
        _ => default,
    }
}

/// "HH:MM" ou "H:MM" (0:00 a 23:59). Qualquer outra coisa = `None`.
pub(crate) fn parse_hhmm(value: &str) -> Option<TimeOfDay> {
    let (h, m) = value.trim().split_once(':')?;
    let valid = |s: &str, max_len: usize| {
        !s.is_empty() && s.len() <= max_len && s.chars().all(|c| c.is_ascii_digit())
    };
    if !valid(h, 2) || m.len() != 2 || !valid(m, 2) {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

#[cfg(test)]
pub(crate) fn format_hhmm((h, m): TimeOfDay) -> String {
    format!("{:02}:{:02}", h, m)
}

/// Dia da semana gravado como número: "0" = domingo ... "6" = sábado.
pub(crate) fn parse_weekday(value: &str) -> Option<Weekday> {
    Some(match value.trim() {
        "0" => Weekday::Sun,
        "1" => Weekday::Mon,
        "2" => Weekday::Tue,
        "3" => Weekday::Wed,
        "4" => Weekday::Thu,
        "5" => Weekday::Fri,
        "6" => Weekday::Sat,
        _ => return None,
    })
}

impl Schedule {
    /// Interpreta as opções (`get` devolve o valor da opção, "" se não existir).
    /// Se tudo vier desligado, "Ao abrir o aplicativo" vale como ligado (a tela impede desligar
    /// o último, mas o arquivo de configuração pode ter sido editado).
    pub(crate) fn from_options(get: impl Fn(&str) -> String) -> Self {
        let daily = parse_flag(&get(OPT_DAILY), false)
            .then(|| parse_hhmm(&get(OPT_DAILY_TIME)).unwrap_or(DEFAULT_TIME));
        let weekly = parse_flag(&get(OPT_WEEKLY), false).then(|| {
            (
                parse_weekday(&get(OPT_WEEKLY_DAY)).unwrap_or(DEFAULT_WEEKDAY),
                parse_hhmm(&get(OPT_WEEKLY_TIME)).unwrap_or(DEFAULT_TIME),
            )
        });
        let on_boot = parse_flag(&get(OPT_ON_BOOT), true);
        let mut on_open = parse_flag(&get(OPT_ON_OPEN), true);
        if !on_boot && !on_open && daily.is_none() && weekly.is_none() {
            on_open = true;
        }
        Schedule {
            on_boot,
            on_open,
            daily,
            weekly,
            mode: UpdateMode::from_option(&get(OPT_MODE)),
        }
    }

    /// Lê as opções gravadas na configuração deste processo.
    pub(crate) fn current() -> Self {
        Self::from_options(|key| hbb_common::config::Config::get_option(key))
    }

    /// Tem gatilho por horário (diário ou semanal)?
    pub(crate) fn has_timed_trigger(&self) -> bool {
        self.daily.is_some() || self.weekly.is_some()
    }
}

fn at_time(date: chrono::NaiveDate, (h, m): TimeOfDay) -> NaiveDateTime {
    // h < 24 e m < 60 garantidos por parse_hhmm / DEFAULT_TIME; no pior caso, meia-noite.
    date.and_hms_opt(h, m, 0)
        .unwrap_or_else(|| date.and_hms_opt(0, 0, 0).unwrap())
}

/// Última ocorrência do horário diário que já passou (hoje, se o horário já chegou; senão ontem).
pub(crate) fn latest_daily_occurrence(now: NaiveDateTime, time: TimeOfDay) -> NaiveDateTime {
    let today = at_time(now.date(), time);
    if today <= now {
        today
    } else {
        today - ChronoDuration::days(1)
    }
}

/// Última ocorrência do dia da semana e horário que já passou.
pub(crate) fn latest_weekly_occurrence(
    now: NaiveDateTime,
    weekday: Weekday,
    time: TimeOfDay,
) -> NaiveDateTime {
    let days_back = (now.weekday().num_days_from_sunday() + 7 - weekday.num_days_from_sunday()) % 7;
    let candidate = at_time(now.date() - ChronoDuration::days(days_back as i64), time);
    if candidate <= now {
        candidate
    } else {
        candidate - ChronoDuration::days(7)
    }
}

/// O gatilho por horário venceu desde a última verificação? Se a máquina estava desligada na
/// hora marcada, a ocorrência fica "posterior à última verificação" e a checagem acontece assim
/// que o serviço sobe (catch-up). Sem última verificação (ou com ela no futuro, relógio
/// ajustado) conta como vencido: uma checagem a mais não faz mal.
pub(crate) fn scheduled_check_due(
    schedule: &Schedule,
    last_check: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> bool {
    if !schedule.has_timed_trigger() {
        return false;
    }
    let last = match last_check {
        Some(last) if last <= now => last,
        _ => return true,
    };
    schedule
        .daily
        .is_some_and(|t| latest_daily_occurrence(now, t) > last)
        || schedule
            .weekly
            .is_some_and(|(d, t)| latest_weekly_occurrence(now, d, t) > last)
}

/// Próxima ocorrência por horário depois de `now` (só para o log).
pub(crate) fn next_scheduled_occurrence(
    schedule: &Schedule,
    now: NaiveDateTime,
) -> Option<NaiveDateTime> {
    let daily = schedule
        .daily
        .map(|t| latest_daily_occurrence(now, t) + ChronoDuration::days(1));
    let weekly = schedule
        .weekly
        .map(|(d, t)| latest_weekly_occurrence(now, d, t) + ChronoDuration::days(7));
    match (daily, weekly) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Segundos Unix gravados em `OPT_LAST_CHECK`.
pub(crate) fn parse_epoch(value: &str) -> Option<i64> {
    value.trim().parse::<i64>().ok().filter(|v| *v > 0)
}

/// Segundos Unix -> data e hora locais.
pub(crate) fn local_from_epoch(secs: i64) -> Option<NaiveDateTime> {
    Local
        .timestamp_opt(secs, 0)
        .earliest()
        .map(|d| d.naive_local())
}

pub(crate) fn local_now() -> NaiveDateTime {
    Local::now().naive_local()
}

/// `OPT_AVAILABLE` ainda vale? Só se for uma release maior que a instalada (depois de
/// atualizar, a opção antiga não pode continuar perguntando).
pub(crate) fn available_is_pending(value: &str, installed_release: u32) -> bool {
    value
        .trim()
        .parse::<u32>()
        .is_ok_and(|release| release > installed_release)
}

/// Proteção dos 7 dias: a última checagem concluída é de 7 dias atrás ou mais (ou não existe,
/// ou está no futuro por relógio ajustado)? Então verifica de qualquer jeito, mesmo que nenhum
/// gatilho tenha disparado (PC que nunca é reiniciado e onde o aplicativo nunca é aberto).
pub(crate) fn check_overdue(last_check_epoch: Option<i64>, now_epoch: i64) -> bool {
    match last_check_epoch {
        Some(last) if last <= now_epoch => now_epoch - last >= MAX_SECS_WITHOUT_UPDATE,
        _ => true,
    }
}

/// Proteção dos 7 dias no modo aviso: o aviso `available` (ainda válido) está pendente desde
/// `since` há 7 dias ou mais? Então a versão é instalada em silêncio. `since` ausente ou no
/// futuro não conta (o serviço regrava o instante na próxima checagem).
pub(crate) fn notice_overdue(
    available: &str,
    since: &str,
    installed_release: u32,
    now_epoch: i64,
) -> bool {
    if !available_is_pending(available, installed_release) {
        return false;
    }
    parse_epoch(since).is_some_and(|s| s <= now_epoch && now_epoch - s >= MAX_SECS_WITHOUT_UPDATE)
}

/// Instante a gravar em `OPT_AVAILABLE_SINCE` ao anotar um aviso: o antigo, se já havia aviso
/// pendente com instante válido (uma release mais nova não zera a contagem); senão, agora.
pub(crate) fn notice_since_to_keep(
    prev_available: &str,
    prev_since: &str,
    installed_release: u32,
    now_epoch: i64,
) -> i64 {
    match parse_epoch(prev_since) {
        Some(s) if s <= now_epoch && available_is_pending(prev_available, installed_release) => s,
        _ => now_epoch,
    }
}

/// Decide se a checagem automática roda neste instante. Com uma nova tentativa pendente
/// (`retry_at`: falha, conexão ativa, instalador que falhou), só ela vale, e só a partir da hora
/// marcada; sem pendência, vale o que a agenda diz.
pub(crate) fn should_run_auto_check(
    retry_at: Option<std::time::Instant>,
    now: std::time::Instant,
    schedule_due: bool,
) -> bool {
    match retry_at {
        Some(at) => now >= at,
        None => schedule_due,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, 0)
            .unwrap()
    }

    fn schedule_from(pairs: &[(&str, &str)]) -> Schedule {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Schedule::from_options(|k| map.get(k).cloned().unwrap_or_default())
    }

    fn daily_at(h: u32, m: u32) -> Schedule {
        Schedule {
            on_boot: false,
            on_open: true,
            daily: Some((h, m)),
            weekly: None,
            mode: UpdateMode::Silent,
        }
    }

    fn weekly_at(day: Weekday, h: u32, m: u32) -> Schedule {
        Schedule {
            on_boot: false,
            on_open: true,
            daily: None,
            weekly: Some((day, (h, m))),
            mode: UpdateMode::Silent,
        }
    }

    #[test]
    fn hhmm_is_parsed_strictly() {
        assert_eq!(parse_hhmm("12:00"), Some((12, 0)));
        assert_eq!(parse_hhmm("0:05"), Some((0, 5)));
        assert_eq!(parse_hhmm("00:00"), Some((0, 0)));
        assert_eq!(parse_hhmm(" 23:59 "), Some((23, 59)));
        for bad in [
            "", "24:00", "12:60", "12", "12:5", "1200", "ab:cd", "-1:00", "12:00:00", "123:00",
            "+1:00", ":30", "12:",
        ] {
            assert_eq!(parse_hhmm(bad), None, "{bad:?}");
        }
        assert_eq!(format_hhmm((7, 5)), "07:05");
        assert_eq!(parse_hhmm(&format_hhmm((18, 30))), Some((18, 30)));
    }

    #[test]
    fn weekday_is_zero_for_sunday_to_six_for_saturday() {
        assert_eq!(parse_weekday("0"), Some(Weekday::Sun));
        assert_eq!(parse_weekday("1"), Some(Weekday::Mon));
        assert_eq!(parse_weekday("6"), Some(Weekday::Sat));
        assert_eq!(parse_weekday("7"), None);
        assert_eq!(parse_weekday(""), None);
        assert_eq!(parse_weekday("seg"), None);
    }

    #[test]
    fn factory_defaults_are_boot_and_open_only() {
        let s = schedule_from(&[]);
        assert!(s.on_boot);
        assert!(s.on_open);
        assert_eq!(s.daily, None);
        assert_eq!(s.weekly, None);
        assert_eq!(s.mode, DEFAULT_MODE);
        assert!(!s.has_timed_trigger());
    }

    #[test]
    fn timed_triggers_use_defaults_for_missing_or_invalid_values() {
        let s = schedule_from(&[
            (OPT_DAILY, "Y"),
            (OPT_DAILY_TIME, "99:99"),
            (OPT_WEEKLY, "Y"),
        ]);
        assert_eq!(s.daily, Some(DEFAULT_TIME));
        assert_eq!(s.weekly, Some((DEFAULT_WEEKDAY, DEFAULT_TIME)));
        assert_eq!(DEFAULT_WEEKDAY, Weekday::Mon);
        assert_eq!(DEFAULT_TIME, (12, 0));
        let s = schedule_from(&[
            (OPT_DAILY, "Y"),
            (OPT_DAILY_TIME, "08:30"),
            (OPT_WEEKLY, "Y"),
            (OPT_WEEKLY_DAY, "5"),
            (OPT_WEEKLY_TIME, "17:45"),
        ]);
        assert_eq!(s.daily, Some((8, 30)));
        assert_eq!(s.weekly, Some((Weekday::Fri, (17, 45))));
        // Gatilho desligado ignora o horário gravado.
        let s = schedule_from(&[(OPT_DAILY, "N"), (OPT_DAILY_TIME, "08:30")]);
        assert_eq!(s.daily, None);
    }

    #[test]
    fn everything_off_is_treated_as_on_open() {
        let s = schedule_from(&[(OPT_ON_BOOT, "N"), (OPT_ON_OPEN, "N")]);
        assert!(s.on_open);
        assert!(!s.on_boot);
        // Com outro gatilho ligado, "ao abrir" desligado é respeitado.
        let s = schedule_from(&[(OPT_ON_BOOT, "N"), (OPT_ON_OPEN, "N"), (OPT_DAILY, "Y")]);
        assert!(!s.on_open);
        let s = schedule_from(&[(OPT_ON_OPEN, "N")]);
        assert!(!s.on_open);
        assert!(s.on_boot);
    }

    #[test]
    fn mode_defaults_and_parses() {
        assert_eq!(UpdateMode::from_option("silent"), UpdateMode::Silent);
        assert_eq!(UpdateMode::from_option("notify"), UpdateMode::Notify);
        assert_eq!(UpdateMode::from_option(""), DEFAULT_MODE);
        assert_eq!(UpdateMode::from_option("lixo"), DEFAULT_MODE);
        assert_eq!(
            schedule_from(&[(OPT_MODE, "notify")]).mode,
            UpdateMode::Notify
        );
    }

    #[test]
    fn flag_values() {
        assert!(parse_flag("Y", false));
        assert!(!parse_flag("N", true));
        assert!(parse_flag("", true));
        assert!(!parse_flag("", false));
        assert!(parse_flag("talvez", true));
    }

    #[test]
    fn latest_daily_occurrence_is_today_or_yesterday() {
        // 2026-12-17 é quinta-feira.
        assert_eq!(
            latest_daily_occurrence(dt(2026, 12, 17, 12, 30), (12, 0)),
            dt(2026, 12, 17, 12, 0)
        );
        assert_eq!(
            latest_daily_occurrence(dt(2026, 12, 17, 12, 0), (12, 0)),
            dt(2026, 12, 17, 12, 0)
        );
        assert_eq!(
            latest_daily_occurrence(dt(2026, 12, 17, 11, 59), (12, 0)),
            dt(2026, 12, 16, 12, 0)
        );
        // Virada de mês e de ano.
        assert_eq!(
            latest_daily_occurrence(dt(2027, 1, 1, 0, 30), (12, 0)),
            dt(2026, 12, 31, 12, 0)
        );
    }

    #[test]
    fn latest_weekly_occurrence_goes_back_to_the_right_day() {
        // Quinta 2026-12-17 12:30.
        let now = dt(2026, 12, 17, 12, 30);
        // Mesmo dia, horário já passou.
        assert_eq!(
            latest_weekly_occurrence(now, Weekday::Thu, (12, 0)),
            dt(2026, 12, 17, 12, 0)
        );
        // Mesmo dia, horário ainda não chegou: semana passada.
        assert_eq!(
            latest_weekly_occurrence(now, Weekday::Thu, (13, 0)),
            dt(2026, 12, 10, 13, 0)
        );
        // Segunda: três dias atrás.
        assert_eq!(
            latest_weekly_occurrence(now, Weekday::Mon, (12, 0)),
            dt(2026, 12, 14, 12, 0)
        );
        // Sexta: já passou na semana anterior (6 dias atrás).
        assert_eq!(
            latest_weekly_occurrence(now, Weekday::Fri, (9, 0)),
            dt(2026, 12, 11, 9, 0)
        );
        // Domingo (0) e virada de ano.
        assert_eq!(
            latest_weekly_occurrence(dt(2027, 1, 2, 10, 0), Weekday::Sun, (8, 0)),
            dt(2026, 12, 27, 8, 0)
        );
    }

    #[test]
    fn daily_is_due_only_after_the_scheduled_time_passes() {
        let s = daily_at(12, 0);
        // Verificou hoje às 8h: ainda não deu 12h.
        assert!(!scheduled_check_due(
            &s,
            Some(dt(2026, 12, 17, 8, 0)),
            dt(2026, 12, 17, 11, 59)
        ));
        // Passou das 12h: venceu.
        assert!(scheduled_check_due(
            &s,
            Some(dt(2026, 12, 17, 8, 0)),
            dt(2026, 12, 17, 12, 0)
        ));
        // Verificou depois das 12h: não repete até amanhã.
        assert!(!scheduled_check_due(
            &s,
            Some(dt(2026, 12, 17, 12, 1)),
            dt(2026, 12, 17, 23, 59)
        ));
        assert!(scheduled_check_due(
            &s,
            Some(dt(2026, 12, 17, 12, 1)),
            dt(2026, 12, 18, 12, 0)
        ));
    }

    #[test]
    fn catch_up_runs_once_after_the_pc_was_off_at_the_scheduled_time() {
        let s = daily_at(12, 0);
        // Última verificação anteontem; PC desligado ontem às 12h; ligou hoje às 15h.
        let last = dt(2026, 12, 15, 12, 5);
        let now = dt(2026, 12, 17, 15, 0);
        assert!(scheduled_check_due(&s, Some(last), now));
        // Depois da verificação do catch-up, não repete.
        assert!(!scheduled_check_due(
            &s,
            Some(now),
            now + ChronoDuration::minutes(1)
        ));
        // Semanal: segunda 12:00, PC desligado na segunda inteira, ligou na terça.
        let w = weekly_at(Weekday::Mon, 12, 0);
        assert!(scheduled_check_due(
            &w,
            Some(dt(2026, 12, 7, 12, 5)),
            dt(2026, 12, 15, 9, 0)
        ));
        assert!(!scheduled_check_due(
            &w,
            Some(dt(2026, 12, 14, 12, 5)),
            dt(2026, 12, 17, 9, 0)
        ));
    }

    #[test]
    fn weekly_and_daily_combine_with_or() {
        let s = Schedule {
            daily: Some((12, 0)),
            weekly: Some((Weekday::Mon, (6, 0))),
            ..daily_at(12, 0)
        };
        // Quarta 11h; verificou terça 13h: diário (12h de hoje) ainda não; semanal (segunda 6h) já foi.
        assert!(!scheduled_check_due(
            &s,
            Some(dt(2026, 12, 15, 13, 0)),
            dt(2026, 12, 16, 11, 0)
        ));
        assert!(scheduled_check_due(
            &s,
            Some(dt(2026, 12, 15, 13, 0)),
            dt(2026, 12, 16, 12, 0)
        ));
        // Segunda 06:00 vence o semanal mesmo com o diário em dia.
        let only_weekly = weekly_at(Weekday::Mon, 6, 0);
        assert!(scheduled_check_due(
            &only_weekly,
            Some(dt(2026, 12, 7, 6, 1)),
            dt(2026, 12, 14, 6, 0)
        ));
    }

    #[test]
    fn no_timed_trigger_is_never_due_and_unknown_last_check_is_due() {
        let none = schedule_from(&[]);
        assert!(!scheduled_check_due(&none, None, dt(2026, 12, 17, 12, 0)));
        let s = daily_at(12, 0);
        // Nunca verificou.
        assert!(scheduled_check_due(&s, None, dt(2026, 12, 17, 3, 0)));
        // Última verificação no futuro (relógio mudou): conta como vencido.
        assert!(scheduled_check_due(
            &s,
            Some(dt(2027, 1, 1, 0, 0)),
            dt(2026, 12, 17, 3, 0)
        ));
    }

    #[test]
    fn next_occurrence_is_the_earliest_future_one() {
        let now = dt(2026, 12, 17, 12, 30);
        assert_eq!(next_scheduled_occurrence(&schedule_from(&[]), now), None);
        assert_eq!(
            next_scheduled_occurrence(&daily_at(12, 0), now),
            Some(dt(2026, 12, 18, 12, 0))
        );
        assert_eq!(
            next_scheduled_occurrence(&daily_at(13, 0), now),
            Some(dt(2026, 12, 17, 13, 0))
        );
        assert_eq!(
            next_scheduled_occurrence(&weekly_at(Weekday::Mon, 12, 0), now),
            Some(dt(2026, 12, 21, 12, 0))
        );
        let both = Schedule {
            daily: Some((12, 0)),
            weekly: Some((Weekday::Fri, (9, 0))),
            ..daily_at(12, 0)
        };
        assert_eq!(
            next_scheduled_occurrence(&both, now),
            Some(dt(2026, 12, 18, 9, 0))
        );
    }

    #[test]
    fn epoch_option_and_local_conversion() {
        assert_eq!(parse_epoch("1766000000"), Some(1_766_000_000));
        assert_eq!(parse_epoch(" 5 "), Some(5));
        assert_eq!(parse_epoch(""), None);
        assert_eq!(parse_epoch("0"), None);
        assert_eq!(parse_epoch("-3"), None);
        assert_eq!(parse_epoch("x"), None);
        // A conversão é consistente com o relógio local (sem depender do fuso da máquina).
        let a = local_from_epoch(1_766_000_000).unwrap();
        let b = local_from_epoch(1_766_000_000 + 3600).unwrap();
        assert!(b > a);
    }

    #[test]
    fn stale_available_option_is_dropped_after_updating() {
        assert!(available_is_pending("9", 8));
        assert!(!available_is_pending("8", 8));
        assert!(!available_is_pending("7", 8));
        assert!(!available_is_pending("", 8));
        assert!(!available_is_pending("lixo", 8));
    }

    #[test]
    fn seven_days_without_a_check_forces_one() {
        const DAY: i64 = 24 * 60 * 60;
        let now = 1_800_000_000;
        assert!(!check_overdue(Some(now - DAY), now));
        assert!(!check_overdue(Some(now - 7 * DAY + 1), now));
        assert!(check_overdue(Some(now - 7 * DAY), now));
        assert!(check_overdue(Some(now - 30 * DAY), now));
        assert!(check_overdue(None, now));
        // Relógio voltou: última checagem "no futuro" conta como vencida.
        assert!(check_overdue(Some(now + DAY), now));
    }

    #[test]
    fn notice_pending_for_seven_days_installs_silently() {
        const DAY: i64 = 24 * 60 * 60;
        let now = 1_800_000_000;
        let since = |d: i64| (now - d * DAY).to_string();
        assert!(!notice_overdue("9", &since(6), 8, now));
        assert!(notice_overdue("9", &since(7), 8, now));
        assert!(notice_overdue("9", &since(20), 8, now));
        // Aviso de release já instalada, vazio ou sem instante: nunca força.
        assert!(!notice_overdue("8", &since(20), 8, now));
        assert!(!notice_overdue("", &since(20), 8, now));
        assert!(!notice_overdue("9", "", 8, now));
        assert!(!notice_overdue("9", &(now + DAY).to_string(), 8, now));
    }

    #[test]
    fn newer_release_does_not_restart_the_seven_days() {
        const DAY: i64 = 24 * 60 * 60;
        let now = 1_800_000_000;
        let old = (now - 3 * DAY).to_string();
        // Já havia aviso pendente: mantém o instante antigo.
        assert_eq!(notice_since_to_keep("9", &old, 8, now), now - 3 * DAY);
        // Sem aviso pendente, aviso vencido (já instalado) ou instante inválido/futuro: agora.
        assert_eq!(notice_since_to_keep("", &old, 8, now), now);
        assert_eq!(notice_since_to_keep("8", &old, 8, now), now);
        assert_eq!(notice_since_to_keep("9", "", 8, now), now);
        assert_eq!(
            notice_since_to_keep("9", &(now + DAY).to_string(), 8, now),
            now
        );
    }

    #[test]
    fn pending_retry_overrides_the_schedule() {
        let now = Instant::now();
        // Sem pendência: vale a agenda.
        assert!(should_run_auto_check(None, now, true));
        assert!(!should_run_auto_check(None, now, false));
        // Com pendência no futuro: nada roda, nem a agenda vencida (sem martelar a rede).
        let later = now + Duration::from_secs(60);
        assert!(!should_run_auto_check(Some(later), now, true));
        // Chegou a hora da nova tentativa: roda mesmo sem agenda vencida.
        assert!(should_run_auto_check(Some(now), now, false));
        assert!(should_run_auto_check(
            Some(now),
            now + Duration::from_secs(1),
            false
        ));
    }
}
