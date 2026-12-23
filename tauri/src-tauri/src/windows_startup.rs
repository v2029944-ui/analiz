//! A native window independent of WebView2, the database and the setup thread.
//! Dropping the sole sender ends the window on both success and early return.
use crate::storage::StartupPhase;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::{CreateFontIndirectW, DeleteObject, UpdateWindow, HFONT},
    UI::{Controls::*, HiDpi::*, WindowsAndMessaging::*},
};

fn caption(phase: StartupPhase) -> &'static str {
    use StartupPhase::*;
    match phase {
        Starting => "Запускаем приложение…",
        Local => "Открываем личную базу…",
        Shared => "Проверяем подключение к общей базе…",
        Backup | CopiedBytes(..) => "Создаём резервную копию общей базы…",
        CheckCopy => "Сверяем резервную копию с оригиналом…",
        RestoreCheck => "Проверяем восстановление из копии…",
        RestoredDays(..) => "Восстанавливаем отчёты для проверки…",
        RestoreIntegrity => "Проверяем целостность восстановленных данных…",
        Convert => "Готовим данные к переносу…",
        PreparedDays(..) => "Сверяем дневные отчёты перед переносом…",
        Publish | SavedParts(..) => "Записываем данные в новую базу…",
        Verify | VerifiedTables(..) => "Проверяем перенесённые данные…",
        Activate => "Завершаем переход общей базы…",
        LocalCopy => "Подготавливаем локальную копию…",
        Synchronize => "Проверяем обновления общей базы…",
        Interface => "Открываем основное окно…",
        WaitingForBrowser => "Ждём завершения предыдущего запуска…",
        ConnectionProblem => "Общая база недоступна. Открываем окно…",
    }
}

fn step(phase: StartupPhase) -> &'static str {
    use StartupPhase::*;
    match phase {
        Backup | CopiedBytes(..) | CheckCopy => "Этап 1 из 6",
        RestoreCheck | RestoredDays(..) | RestoreIntegrity => "Этап 2 из 6",
        Convert | PreparedDays(..) => "Этап 3 из 6",
        Publish | SavedParts(..) => "Этап 4 из 6",
        Verify | VerifiedTables(..) => "Этап 5 из 6",
        Activate => "Этап 6 из 6",
        Starting | Local | Shared | LocalCopy | Synchronize | Interface | WaitingForBrowser | ConnectionProblem => "",
    }
}

// A percentage describes the named operation, never a prediction of time
// remaining. If there is no known denominator, show only activity and time.
fn measure(phase: StartupPhase) -> Option<(usize, String)> {
    use StartupPhase::*;
    let (done, total, text) = match phase {
        CopiedBytes(n, total) => {
            let (unit, divisor) = if total >= 10_000_000 { ("МБ", 1_000_000) } else { ("КБ", 1_000) };
            let text = format!("{} из {} {unit}", n / divisor, total.div_ceil(divisor));
            (n as u128, total as u128, text)
        }
        RestoredDays(n, total) | PreparedDays(n, total) =>
            (n as u128, total as u128, format!("Обработано дней {n} из {total}")),
        SavedParts(n, total) =>
            (n as u128, total as u128, format!("Записано частей {n} из {total}")),
        VerifiedTables(n, total) =>
            (n as u128, total as u128, format!("Проверено таблиц {n} из {total}")),
        _ => return None,
    };
    if total == 0 || done > total {
        return None;
    }
    let percent = (done * 100 / total) as usize;
    Some((percent, format!("{text}  ·  {percent} %")))
}

pub fn start() -> Option<Sender<StartupPhase>> {
    let (tx, rx) = mpsc::channel();
    let began = Instant::now();
    let worker = std::thread::Builder::new().name("startup-window".into());
    if let Err(error) = worker.spawn(move || {
        if let Err(error) = display(rx, began, Panel::show) {
            eprintln!("Cannot display startup progress: {error}");
        }
    }) {
        eprintln!("Cannot start progress thread: {error}");
        return None;
    }
    Some(tx)
}

fn transition(current: StartupPhase, next: StartupPhase) -> StartupPhase {
    if current == StartupPhase::ConnectionProblem && next == StartupPhase::Interface {
        current
    } else {
        next
    }
}

fn display(rx: Receiver<StartupPhase>, began: Instant, show: impl FnOnce(&Panel)) -> Result<()> {
    let mut show = Some(show);
    let mut panel = Panel::new()?;
    let mut stage = StartupPhase::Starting;
    loop {
        // Skip stale messages, especially when setup has already ended.
        loop {
            match rx.try_recv() {
                Ok(next) => stage = transition(stage, next),
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => break,
            }
        }
        let seconds = began.elapsed().as_secs();
        if panel.previous != Some((stage, seconds)) {
            panel.update(stage, seconds)?;
            if let Some(show) = show.take() {
                show(&panel);
            }
        }
        if !panel.pump() {
            return Ok(());
        }
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(next) => stage = transition(stage, next),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

// All HWNDs and fonts are created, used and freed on this one thread.
// Destroying the hidden owner destroys the panel and all its controls first.
#[derive(Default)]
struct Panel {
    owner: HWND,
    window: HWND,
    step: HWND,
    stage: HWND,
    detail: HWND,
    busy: HWND,
    amount: HWND,
    previous: Option<(StartupPhase, u64)>,
    counted: Option<bool>,
    timer: HWND,
    fonts: [HFONT; 2],
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if !self.owner.is_invalid() {
                let _ = DestroyWindow(self.owner);
            }
            for font in self.fonts {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

impl Panel {
    fn new() -> Result<Self> {
        let mut panel = Self::default();
        // SAFETY: All input structures have their documented sizes and remain
        // live for the duration of the calls. Only system classes are used.
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_PROGRESS_CLASS,
            }).ok()?;
            let mut area = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default())?;
            // Explorer and process monitors should only see the main WebView
            // as an unowned app window. Never take the foreground on startup.
            let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            panel.owner = CreateWindowExW(
                style, w!("STATIC"), w!(""), WS_POPUP, area.left, area.top,
                1, 1, None, None, None, None,
            )?;
            let dpi = GetDpiForWindow(panel.owner).max(96);
            let px = |n: i32| (n * dpi as i32 + 48) / 96;
            let mut metrics = NONCLIENTMETRICSW {
                cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default()
            };
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS.0, metrics.cbSize, Some((&raw mut metrics).cast()), 0, dpi,
            )?;
            let mut font = metrics.lfMessageFont;
            let line = (-font.lfHeight).max(px(16));
            font.lfHeight = -line;
            panel.fonts[0] = CreateFontIndirectW(&font);
            font.lfHeight = -line - px(7);
            font.lfWeight = 600;
            panel.fonts[1] = CreateFontIndirectW(&font);
            let width = (line * 31).min(area.right - area.left);
            let height = line * 7 + px(88);
            panel.window = CreateWindowExW(
                style, w!("STATIC"), w!(""), WS_POPUP | WS_BORDER | WS_CLIPCHILDREN,
                area.left + (area.right - area.left - width) / 2,
                area.top + (area.bottom - area.top - height) / 2,
                width, height, Some(panel.owner), None, None, None,
            )?;
            let pad = px(24);
            let inner = width - 2 * pad;
            let right = line * 7;
            let label = |text: &str, x, y, w, h, font: HFONT| -> Result<HWND> {
                let control = CreateWindowExW(
                    Default::default(), w!("STATIC"), &HSTRING::from(text), WS_CHILD | WS_VISIBLE,
                    x, y, w, h, Some(panel.window), None, None, None,
                )?;
                SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
                Ok(control)
            };
            let body = panel.fonts[0];
            let footer = height - px(34) - line * 2;
            label("Анализ работ", pad, px(18), inner - right, line * 2 + px(4), panel.fonts[1])?;
            panel.step = label("", pad + inner - right, px(24), right, line * 2, body)?;
            panel.stage = label("", pad, px(30) + line * 2, inner, line * 3, body)?;
            panel.detail = label("", pad, footer, inner - right, line * 3, body)?;
            panel.timer = label("", pad + inner - right, footer, right, line * 2, body)?;
            let bar = |style: WINDOW_STYLE| CreateWindowExW(
                Default::default(), PROGRESS_CLASSW, w!(""), WS_CHILD | style,
                pad, footer - px(24), inner, px(9),
                Some(panel.window), None, None, None,
            );
            panel.busy = bar(WINDOW_STYLE(PBS_MARQUEE))?;
            panel.amount = bar(WINDOW_STYLE(0))?;
        }
        Ok(panel)
    }

    fn update(&mut self, phase: StartupPhase, seconds: u64) -> Result<()> {
        let time = format!("Прошло {:02}:{:02}", seconds / 60, seconds % 60);
        let old = self.previous.replace((phase, seconds));
        let last = old.map(|(p, _)| p);
        unsafe {
            if old.is_none_or(|(_, s)| s != seconds) {
                SetWindowTextW(self.timer, &HSTRING::from(time))?;
            }
            if last == Some(phase) {
                return Ok(());
            }
            if last.map(step) != Some(step(phase)) {
                SetWindowTextW(self.step, &HSTRING::from(step(phase)))?;
            }
            if last.map(caption) != Some(caption(phase)) {
                SetWindowTextW(self.stage, &HSTRING::from(caption(phase)))?;
            }
            let measurement = measure(phase);
            let counted = measurement.is_some();
            let detail = match measurement {
                Some((percent, text)) => {
                    SendMessageW(self.amount, PBM_SETPOS, Some(WPARAM(percent)), None);
                    text
                }
                None if step(phase).is_empty() => "Запуск приложения".to_owned(),
                None => "Переход общей базы".to_owned(),
            };
            SetWindowTextW(self.detail, &HSTRING::from(detail))?;
            if self.counted.replace(counted) != Some(counted) {
                let (hide, show) = if counted { (self.busy, self.amount) } else { (self.amount, self.busy) };
                let _ = ShowWindow(hide, SW_HIDE);
                SendMessageW(self.busy, PBM_SETMARQUEE, Some(WPARAM(usize::from(!counted))), Some(LPARAM(35)));
                let _ = ShowWindow(show, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }

    fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(self.window);
        }
    }

    fn pump(&self) -> bool {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            IsWindow(Some(self.window)).as_bool()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(control: HWND) -> String {
        let mut buffer = [0; 128];
        let len = unsafe { GetWindowTextW(control, &mut buffer) };
        String::from_utf16(&buffer[..len as usize]).unwrap()
    }

    #[test]
    fn native_progress_has_an_owner_and_cannot_steal_focus() {
        let mut panel = Panel::new().unwrap();
        let window = panel.window;
        unsafe {
            assert_eq!(GetWindow(window, GW_OWNER).unwrap(), panel.owner);
            let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
            assert_ne!(style & WS_EX_NOACTIVATE.0, 0);
            assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
            assert!(!IsWindowVisible(window).as_bool());
        }
        panel.update(StartupPhase::Backup, 2).unwrap();
        assert_eq!(text(panel.stage), "Создаём резервную копию общей базы…");
        assert_eq!(text(panel.timer), "Прошло 00:02");
        panel.update(StartupPhase::RestoreCheck, 70).unwrap();
        assert_eq!(text(panel.stage), "Проверяем восстановление из копии…");
        assert_eq!(text(panel.timer), "Прошло 01:10");
        assert_eq!(text(panel.step), "Этап 2 из 6");
        panel.update(StartupPhase::SavedParts(15, 60), 71).unwrap();
        assert_eq!(text(panel.step), "Этап 4 из 6");
        assert_eq!(text(panel.detail), "Записано частей 15 из 60  ·  25 %");
        assert_eq!(unsafe { SendMessageW(panel.amount, PBM_GETPOS, None, None) }.0, 25);
        panel.update(StartupPhase::Synchronize, 72).unwrap();
        assert_eq!(text(panel.step), "");
        assert!(!text(panel.detail).contains('%'));
        assert_eq!(panel.counted, Some(false));
        assert!(panel.pump());
        drop(panel);
        assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
    }

    #[test]
    fn percentages_follow_known_units_not_elapsed_time() {
        use StartupPhase::*;
        assert_eq!(measure(CopiedBytes(25_000_000, 100_000_000)),
            Some((25, "25 из 100 МБ  ·  25 %".to_owned())));
        for phase in [Starting, Local, Shared, CheckCopy, ConnectionProblem, Activate,
                      Synchronize, Interface, RestoredDays(0, 0), PreparedDays(4, 3)] {
            assert_eq!(measure(phase), None);
        }
        for phase in [RestoredDays(2, 3), PreparedDays(2, 3), SavedParts(2, 3), VerifiedTables(2, 3)] {
            assert_eq!(measure(phase).unwrap().0, 66);
        }
        assert_eq!(measure(SavedParts(usize::MAX - 1, usize::MAX)).unwrap().0, 99);
        assert_eq!(measure(VerifiedTables(32, 32)).unwrap().0, 100);
    }

    #[test]
    fn rapid_setup_exit_never_flashes_an_obsolete_window() {
        let (tx, rx) = mpsc::channel();
        tx.send(StartupPhase::Local).unwrap();
        tx.send(StartupPhase::Interface).unwrap();
        drop(tx);
        display(rx, Instant::now(), |_| panic!("setup already ended")).unwrap();
    }

    #[test]
    fn connection_error_survives_handoff_and_exit_releases_the_window() {
        let (tx, rx) = mpsc::channel();
        tx.send(StartupPhase::ConnectionProblem).unwrap();
        tx.send(StartupPhase::Interface).unwrap();
        let mut window = None;
        display(rx, Instant::now(), |panel| {
            window = Some(panel.window);
            assert_eq!(text(panel.stage), caption(StartupPhase::ConnectionProblem));
            drop(tx);
        }).unwrap();
        assert!(!unsafe { IsWindow(window) }.as_bool());
    }
}
