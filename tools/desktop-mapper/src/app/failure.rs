//! Failures the operator can see. A double-clicked program has no console, so what it writes to
//! stderr is lost; on Windows and macOS these show a message box too.

fn advice() -> String {
    format!("Email a picture of this message to {}.", desktop_mapper::send::send_to_text())
}

/// Reports that no renderer could open the window. `details` has one line per renderer tried.
pub fn window_failed(details: &str) {
    let text = format!("Settings Mapper couldn't open its window.\n\n{details}\n\n{}", advice());
    eprintln!("{text}");
    message_box(&text);
}

/// Shows a panic in a message box as well as on stderr.
pub fn report_panics() {
    let standard = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        standard(info);
        message_box(&format!("Settings Mapper stopped unexpectedly.\n\n{info}\n\n{}", advice()));
    }));
}

#[cfg(windows)]
fn message_box(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    // SAFETY: both strings outlive the call, and no owner window is passed.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Settings Mapper"), MB_OK | MB_ICONERROR) };
}

/// `osascript` shows the alert from a process of its own, so it needs no window of this program
/// and can be raised from any thread, the camera's included. It returns once the alert is dismissed.
#[cfg(target_os = "macos")]
fn message_box(text: &str) {
    // A failure to start it leaves what stderr got.
    let _ = alert_command(text).status();
}

/// The command that shows `text` in an alert. The text is an argument to the script, never part of
/// it, so nothing in a panic's message is read as AppleScript.
#[cfg(target_os = "macos")]
fn alert_command(text: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/osascript");
    let script = ["on run argv", "display alert \"Settings Mapper\" message (item 1 of argv) as critical", "end run"];
    for line in script {
        command.args(["-e", line]);
    }
    command.arg(text);
    command
}

/// Elsewhere the program runs from a terminal, which shows stderr.
#[cfg(not(any(windows, target_os = "macos")))]
fn message_box(_text: &str) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn hands_the_alert_its_text_as_an_argument() {
        let text = "stopped at \"a quoted\" place\nwith a \\ in it";
        let command = super::alert_command(text);
        let arguments: Vec<&str> = command.get_args().filter_map(|argument| argument.to_str()).collect();
        let (message, script) = arguments.split_last().unwrap();
        assert_eq!(*message, text);
        assert!(script.iter().all(|part| !part.contains("quoted")));
        assert!(script.contains(&"display alert \"Settings Mapper\" message (item 1 of argv) as critical"));
    }
}
