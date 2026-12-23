//! WebView2 may still own its data folder after the previous app exited.
//! Retry only creation of the hidden main window, on the same UI thread.
//! The caller retains the existing database lease, workspace and profile.
use std::time::{Duration, Instant};

pub(super) fn busy(error: &tauri::Error) -> bool {
    let tauri::Error::Runtime(tauri_runtime::Error::CreateWebview(source)) = error else {
        return false;
    };
    matches!(
        source.downcast_ref::<wry::Error>(),
        Some(wry::Error::WebView2Error(webview2_com::Error::WindowsError(e)))
            if e.code() == windows::core::HRESULT::from_win32(170) // ERROR_BUSY
    )
}

pub fn open<T>(
    create: impl FnMut() -> tauri::Result<T>,
    waiting: impl FnOnce(),
) -> tauri::Result<T> {
    retry(create, waiting, std::thread::sleep)
}

fn retry<T>(
    mut create: impl FnMut() -> tauri::Result<T>,
    waiting: impl FnOnce(),
    mut sleep: impl FnMut(Duration),
) -> tauri::Result<T> {
    let mut error = match create() {
        Err(error) if busy(&error) => error,
        result => return result,
    };
    waiting();
    let start = Instant::now();
    let limit = Duration::from_secs(12);
    // Neither the retry count nor the time spent waiting can grow unbounded.
    for ms in [100, 200, 400, 800].into_iter().chain(std::iter::repeat_n(1000, 10)) {
        let delay = Duration::from_millis(ms);
        if start.elapsed() + delay > limit {
            break;
        }
        sleep(delay);
        match create() {
            Err(next) if busy(&next) => error = next,
            result => return result,
        }
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webview_error(code: u32) -> tauri::Error {
        let result = windows::core::HRESULT::from_win32(code);
        let inner = webview2_com::Error::WindowsError(windows::core::Error::from_hresult(result));
        let browser = wry::Error::WebView2Error(inner);
        tauri_runtime::Error::CreateWebview(Box::new(browser)).into()
    }

    #[test]
    fn fresh_launch_has_no_delay_or_notice() {
        let opened = retry(|| Ok(1), || panic!("unexpected retry"), |_| panic!("delay"));
        assert_eq!(opened.unwrap(), 1);
    }

    #[test]
    fn transient_busy_opens_once_and_stops_at_success() {
        let mut calls = 0;
        let mut notice = 0;
        let mut waits = Vec::new();
        let result = retry(
            || {
                calls += 1;
                if calls < 3 { Err(webview_error(170)) } else { Ok(calls) }
            },
            || notice += 1,
            |delay| waits.push(delay.as_millis()),
        );
        assert_eq!(result.unwrap(), 3);
        assert_eq!((calls, notice), (3, 1));
        assert_eq!(waits, [100, 200]);
    }

    #[test]
    fn persistent_busy_stops_and_returns_the_error() {
        let mut waited = Duration::ZERO;
        let mut calls = 0;
        let result = retry::<()>(
            || { calls += 1; Err(webview_error(170)) },
            || {},
            |delay| waited += delay,
        );
        assert!(busy(&result.unwrap_err()));
        assert_eq!(calls, 15);
        assert_eq!(waited, Duration::from_millis(11500));
    }

    #[test]
    fn other_errors_even_with_matching_text_are_never_retried() {
        let other = tauri_runtime::Error::CreateWebview(Box::new(std::io::Error::other(
            "WindowsError HRESULT(0x800700AA)",
        )));
        assert!(!busy(&other.into()));
        assert!(!busy(&webview_error(5)));
        let mut calls = 0;
        let result = retry::<()>(
            || { calls += 1; Err(webview_error(if calls == 1 { 170 } else { 5 })) },
            || {},
            |_| {},
        );
        assert!(!busy(&result.unwrap_err()));
        assert_eq!(calls, 2);
    }
}
