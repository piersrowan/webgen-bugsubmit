//! Bug Submit -- send feedback plus a diagnostic snapshot to the WebGen maintainers.
//!
//! The window is a message box, an optional email (remembered in the shared profile so every
//! WebGen app can pre-fill it), and a plainly-shown preview of exactly what is attached: a
//! hardware report and a process list. Submit POSTs the payload to the feedback endpoint via
//! `curl`, authenticated by a pre-shared key baked into the image (`/etc/webgen/feedback.key`) --
//! anti-spam, not secret, and never surfaced in the UI.

use adw::prelude::*;
use gtk::glib::clone;
use gtk::{gio, glib};
use webgen_registry::Registry;

const APP_ID: &str = "com.webgen.BugSubmit";
const PROFILE_NS: &str = "com.webgen.Profile"; // shared user profile; every app reads/writes here
const ENDPOINT: &str = "https://www.webgen.com.au/linux/feedback.php";
const KEYFILE: &str = "/etc/webgen/feedback.key";

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

// ---- shared profile (registry namespace com.webgen.Profile) --------------------------------
fn profile_email() -> String {
    Registry::open_default()
        .ok()
        .and_then(|r| r.get_string(PROFILE_NS, "email"))
        .unwrap_or_default()
}
fn save_profile_email(email: &str) {
    let email = email.trim();
    if email.is_empty() {
        return;
    }
    if let Ok(r) = Registry::open_default() {
        let _ = r.set_string(PROFILE_NS, "email", email);
    }
}

// ---- diagnostics ---------------------------------------------------------------------------
fn os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
        })
        .unwrap_or_else(|| "WebGen Linux".into())
}
fn hw_report() -> String {
    if let Ok(s) = std::fs::read_to_string("/run/webgen-hwprobe.log") {
        if !s.trim().is_empty() {
            return s;
        }
    }
    std::process::Command::new("webgen-hwprobe")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_else(|| "(hardware report unavailable)".into())
}
fn ps_summary() -> String {
    std::process::Command::new("ps")
        .arg("aux")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_else(|| "(process list unavailable)".into())
}
fn psk() -> String {
    std::fs::read_to_string(KEYFILE).map(|s| s.trim().to_string()).unwrap_or_default()
}

// ---- submit --------------------------------------------------------------------------------
struct Payload {
    message: String,
    email: String,
    version: String,
    hw: String,
    ps: String,
}

/// POST the payload with `curl`. Returns the server's acknowledgement id, or a human error.
fn submit(p: &Payload) -> Result<String, String> {
    let key = psk();
    if key.is_empty() {
        return Err("this system has no feedback key installed".into());
    }
    let out = std::process::Command::new("curl")
        .args(["-sS", "--max-time", "30", "-X", "POST"])
        .arg("-H")
        .arg(format!("X-WebGen-Key: {key}"))
        .arg("--form-string")
        .arg(format!("message={}", p.message))
        .arg("--form-string")
        .arg(format!("email={}", p.email))
        .arg("--form-string")
        .arg(format!("version={}", p.version))
        .arg("--form-string")
        .arg(format!("hwreport={}", p.hw))
        .arg("--form-string")
        .arg(format!("ps={}", p.ps))
        .arg(ENDPOINT)
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("upload failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let body = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if body.starts_with("thanks") {
        Ok(body)
    } else {
        Err(format!("server said: {body}"))
    }
}

// ---- UI ------------------------------------------------------------------------------------
fn build_ui(app: &adw::Application) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .default_width(560)
        .default_height(620)
        .title("Send Feedback")
        .build();

    let toasts = adw::ToastOverlay::new();

    let header = adw::HeaderBar::new();
    let cancel = gtk::Button::with_label("Cancel");
    header.pack_start(&cancel);
    let send = gtk::Button::with_label("Send");
    send.add_css_class("suggested-action");
    header.pack_end(&send);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);

    let intro = gtk::Label::new(Some(
        "Tell us what happened — a bug, an idea, anything at all. Your report helps improve WebGen Linux.",
    ));
    intro.set_wrap(true);
    intro.set_xalign(0.0);
    content.append(&intro);

    // message
    let buffer = gtk::TextBuffer::new(None);
    let text = gtk::TextView::with_buffer(&buffer);
    text.set_wrap_mode(gtk::WrapMode::WordChar);
    text.set_left_margin(8);
    text.set_right_margin(8);
    text.set_top_margin(8);
    text.set_bottom_margin(8);
    let msg_scroller = gtk::ScrolledWindow::builder()
        .min_content_height(150)
        .vexpand(true)
        .has_frame(true)
        .child(&text)
        .build();
    content.append(&msg_scroller);

    // email (remembered in the shared profile)
    let group = adw::PreferencesGroup::new();
    let email_row = adw::EntryRow::builder().title("Email (optional)").build();
    email_row.set_text(&profile_email());
    group.add(&email_row);
    let email_hint = gtk::Label::new(Some(
        "Leave your email if you'd like a reply. It's saved to your WebGen profile for next time.",
    ));
    email_hint.set_wrap(true);
    email_hint.set_xalign(0.0);
    email_hint.add_css_class("dim-label");
    email_hint.add_css_class("caption");
    content.append(&group);
    content.append(&email_hint);

    // transparency: exactly what is attached, shown on demand
    let hw = hw_report();
    let ps = ps_summary();
    let expander = gtk::Expander::new(Some(
        "Included with your report: a hardware report and running processes (click to preview)",
    ));
    let preview = gtk::TextView::new();
    preview.set_editable(false);
    preview.set_monospace(true);
    preview.set_cursor_visible(false);
    preview
        .buffer()
        .set_text(&format!("--- hardware report ---\n{hw}\n\n--- running processes (ps aux) ---\n{ps}"));
    let preview_scroller = gtk::ScrolledWindow::builder()
        .min_content_height(180)
        .has_frame(true)
        .child(&preview)
        .build();
    expander.set_child(Some(&preview_scroller));
    expander.set_margin_top(4);
    content.append(&expander);

    // Diagnostics opt-out. Attached BY DEFAULT (a typical report then carries what we need to fix
    // it), but stated plainly, in bold and red, so sending hardware/process data is clearly the
    // user's choice -- unticking sends the message only.
    let diag_check = gtk::CheckButton::new();
    diag_check.set_active(true);
    let diag_label = gtk::Label::new(None);
    diag_label.set_markup(
        "<b>Send a diagnostic snapshot</b> (hardware report + running processes). \
         <span foreground=\"#c01c28\"><b>Attached by default</b> — untick to send your message only. \
         It's your choice.</span>",
    );
    diag_label.set_wrap(true);
    diag_label.set_xalign(0.0);
    diag_check.set_child(Some(&diag_label));
    diag_check.set_margin_top(4);
    content.append(&diag_check);

    let layout = adw::ToolbarView::new();
    layout.add_top_bar(&header);
    layout.set_content(Some(&content));
    toasts.set_child(Some(&layout));
    window.set_content(Some(&toasts));

    // ---- wiring ----
    cancel.connect_clicked(clone!(#[weak] window, move |_| window.close()));

    let version = os_version();
    send.connect_clicked(clone!(
        #[weak] window,
        #[weak] buffer,
        #[weak] email_row,
        #[weak] send,
        #[weak] toasts,
        #[weak] diag_check,
        move |_| {
            let message = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            if message.trim().is_empty() {
                toasts.add_toast(adw::Toast::new("Please write a message first."));
                return;
            }
            let email = email_row.text().to_string();
            save_profile_email(&email);
            send.set_sensitive(false);
            // Honour the diagnostics choice: attach hw + ps only if the (default-on) box is ticked.
            let include_diag = diag_check.is_active();
            let payload = Payload {
                message,
                email,
                version: version.clone(),
                hw: if include_diag { hw.clone() } else { String::new() },
                ps: if include_diag { ps.clone() } else { String::new() },
            };
            glib::spawn_future_local(clone!(
                #[weak] window,
                #[weak] send,
                #[weak] toasts,
                async move {
                    let res = gio::spawn_blocking(move || submit(&payload))
                        .await
                        .unwrap_or_else(|_| Err("internal error".into()));
                    send.set_sensitive(true);
                    match res {
                        Ok(_) => {
                            toasts.add_toast(adw::Toast::new("Thanks! Your feedback was sent."));
                            glib::timeout_add_local_once(
                                std::time::Duration::from_millis(1200),
                                move || window.close(),
                            );
                        }
                        Err(e) => {
                            toasts.add_toast(adw::Toast::new(&format!("Couldn't send — {e}")));
                        }
                    }
                }
            ));
        }
    ));

    window.present();
}
