mod numbered;

use askpass::command::{self, Segment, Styled};
use askpass::{Kind, Review, parse_review, validate_stdout, write_password};
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

fn main() -> std::process::ExitCode {
    run(std::env::args_os().skip(1))
}

fn run(args: impl IntoIterator<Item = std::ffi::OsString>) -> std::process::ExitCode {
    let review = match parse_review(args) {
        Ok(review) => review,
        Err(error) => {
            eprintln!("askpass: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    if let Err(error) = validate_stdout() {
        eprintln!("askpass: {error}");
        return std::process::ExitCode::FAILURE;
    }

    gtk::gdk::set_allowed_backends("wayland");
    // gtk::init fails unless it opened the default display.
    if gtk::init().is_err() {
        eprintln!("askpass: a Wayland display is required");
        return std::process::ExitCode::FAILURE;
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Dark);
        settings.set_gtk_label_select_on_focus(false);
    }
    if let Some(css) = accent_css(review.kind) {
        install_css(css);
    }

    let app = gtk::Application::new(
        Some("org.askpass.Review"),
        gtk::gio::ApplicationFlags::NON_UNIQUE,
    );
    let submitted = Rc::new(Cell::new(false));
    let submitted_for_window = submitted.clone();
    app.connect_activate(move |app| build_window(app, &review, submitted_for_window.clone()));
    app.run_with_args(&["askpass"]);

    if submitted.get() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

/// Window title, in-content heading, and secret field label for each kind.
const fn wording(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Sudo => (
            "Administrator access requested",
            "Administrator access requested from:",
            "_Password",
        ),
        Kind::Ssh => (
            "SSH authentication requested",
            "SSH authentication requested from:",
            "_Passphrase",
        ),
    }
}

/// Accent overrides for each kind. Sudo keeps the theme's own blue.
const fn accent_css(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Sudo => None,
        Kind::Ssh => Some(include_str!("ssh.css")),
    }
}

/// Apply CSS to the whole process, which only ever shows one dialog.
fn install_css(css: &str) {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(css);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn build_window(app: &gtk::Application, review: &Review, submitted: Rc<Cell<bool>>) {
    let (title, heading_text, secret_label) = wording(review.kind);
    let segments = command::segments(&review.command);
    let (width, max_review_height) = review_size(&segments);
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title(title)
        .default_width(width)
        .build();

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 20);
    outer.set_margin_top(24);
    outer.set_margin_bottom(24);
    outer.set_margin_start(24);
    outer.set_margin_end(24);

    let details = review_details(review, heading_text, &segments);
    details.set_max_content_height(max_review_height);
    outer.append(&details);

    outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let password_section = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let password_label = gtk::Label::new(Some(secret_label));
    password_label.set_use_underline(true);
    password_label.set_xalign(0.0);
    let password = gtk::PasswordEntry::new();
    password.set_show_peek_icon(false);
    password.set_activates_default(false);
    password_label.set_mnemonic_widget(Some(&password));
    password_section.append(&password_label);
    password_section.append(&password);
    outer.append(&password_section);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Cancel");
    let authorize = gtk::Button::with_label("Authorize");
    authorize.set_sensitive(false);
    authorize.add_css_class("suggested-action");
    buttons.append(&cancel);
    buttons.append(&authorize);
    outer.append(&buttons);
    window.set_child(Some(&outer));

    let authorize_for_change = authorize.clone();
    password
        .connect_changed(move |entry| authorize_for_change.set_sensitive(!entry.text().is_empty()));

    let submit = {
        let password = password.clone();
        let app = app.clone();
        move || {
            let text = password.text();
            if text.is_empty() {
                return;
            }
            let result = write_password(&text);
            password.set_text("");
            match result {
                Ok(()) => submitted.set(true),
                Err(error) => eprintln!("askpass: could not write password to stdout: {error}"),
            }
            app.quit();
        }
    };
    let submit = Rc::new(submit);
    let submit_for_button = submit.clone();
    authorize.connect_clicked(move |_| submit_for_button());
    password.connect_activate(move |_| submit());

    let app_for_cancel = app.clone();
    cancel.connect_clicked(move |_| app_for_cancel.quit());
    let app_for_escape = app.clone();
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            app_for_escape.quit();
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);

    window.present();
    password.grab_focus();
}

/// Window width and maximum review height: compact, but with room for about 80
/// columns when an argument has line breaks.
fn review_size(segments: &[Segment]) -> (i32, i32) {
    if segments
        .iter()
        .any(|segment| matches!(segment, Segment::Block { .. }))
    {
        (800, 500)
    } else {
        (560, 420)
    }
}

/// The scrollable review content: origin, command, reason, identity, and
/// execution details.
fn review_details(review: &Review, heading: &str, segments: &[Segment]) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    let sections = gtk::Box::new(gtk::Orientation::Vertical, 20);

    let origin = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let heading = text_label(heading);
    let heading_style = gtk::pango::AttrList::new();
    heading_style.insert(gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Bold));
    heading_style.insert(gtk::pango::AttrFloat::new_scale(1.3));
    heading.set_attributes(Some(&heading_style));
    heading.add_css_class("request-heading");
    origin.append(&heading);
    let path = text_label(&review.working_directory);
    path.set_selectable(true);
    origin.append(&path);
    sections.append(&origin);

    add_command_section(&sections, segments);
    let reason = text_label(&review.reason);
    reason.set_selectable(true);
    sections.append(&reason);

    let identity = gtk::Box::new(gtk::Orientation::Vertical, 6);
    if let Some(run_as_user) = &review.run_as_user {
        add_detail_row(&identity, "Run as:", run_as_user);
    }
    add_detail_row(&identity, "Requested by:", &review.requesting_user);
    if let Some(prompt) = &review.prompt {
        add_detail_row(&identity, "SSH prompt:", prompt);
    }
    if let Some(process) = &review.prompt_process {
        add_detail_row(&identity, "Prompted by:", &format_origin(process));
    }
    sections.append(&identity);
    add_details_section(&sections, review);
    scroll.set_child(Some(&sections));
    scroll
}

fn format_origin(origin: &askpass::Origin) -> String {
    format!("PID {}: {:?}", origin.pid, origin.executable)
}

fn text_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    wrap_label(&label);
    label
}

fn wrap_label(label: &gtk::Label) {
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
}

/// Color of escapes that stand for a character that cannot be shown.
const ESCAPE_COLOR: &str = "#f5c211";

fn add_command_section(container: &gtk::Box, segments: &[Segment]) {
    let frame = gtk::Frame::new(None);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    for segment in segments {
        match segment {
            Segment::Inline(styled) => {
                let label = gtk::Label::new(None);
                show_code(&label, styled);
                content.append(&label);
            }
            Segment::Block { index, text } => {
                let block = gtk::Box::new(gtk::Orientation::Vertical, 6);
                let caption = text_label(&block_caption(*index, text));
                caption.add_css_class("dim-label");
                block.append(&caption);
                let border = gtk::Frame::new(None);
                let lines = numbered::NumberedLines::new(|label| show_code(label, text));
                lines.set_margin_top(8);
                lines.set_margin_bottom(8);
                lines.set_margin_start(8);
                lines.set_margin_end(8);
                border.set_child(Some(&lines));
                block.append(&border);
                content.append(&block);
            }
        }
    }
    frame.set_child(Some(&content));
    container.append(&frame);
}

fn block_caption(index: usize, text: &Styled) -> String {
    format!("Argument {index}, {} lines:", text.text.split('\n').count())
}

fn show_code(label: &gtk::Label, styled: &Styled) {
    label.set_text(&styled.text);
    wrap_label(label);
    label.add_css_class("monospace");
    label.set_selectable(true);
    let attributes = gtk::pango::AttrList::new();
    if let Ok(color) = gtk::pango::Color::parse(ESCAPE_COLOR) {
        for escape in &styled.escapes {
            let mut attribute =
                gtk::pango::AttrColor::new_foreground(color.red(), color.green(), color.blue());
            attribute.set_start_index(u32::try_from(escape.start).unwrap_or(0));
            attribute.set_end_index(u32::try_from(escape.end).unwrap_or(u32::MAX));
            attributes.insert(attribute);
        }
    }
    label.set_attributes(Some(&attributes));
}

fn add_details_section(container: &gtk::Box, review: &Review) {
    let expander = gtk::Expander::new(Some("Request details"));
    let details = gtk::Box::new(gtk::Orientation::Vertical, 10);
    details.set_margin_top(12);
    details.set_margin_start(16);

    add_detail_row(
        &details,
        "Requesting UID:",
        &review.requesting_uid.to_string(),
    );
    let origins = if review.origins.is_empty() {
        "Unavailable".to_owned()
    } else {
        review
            .origins
            .iter()
            .map(format_origin)
            .collect::<Vec<_>>()
            .join("\n")
    };
    add_detail_row(&details, "Request origin:", &origins);
    let provenance = text_label("Request details are supplied by the caller.");
    provenance.add_css_class("dim-label");
    details.append(&provenance);
    expander.set_child(Some(&details));
    container.append(&expander);
}

fn add_detail_row(container: &gtk::Box, title: &str, value: &str) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    let title_label = gtk::Label::new(Some(title));
    title_label.set_valign(gtk::Align::Start);
    title_label.add_css_class("dim-label");
    row.append(&title_label);

    let value_label = text_label(value);
    value_label.set_selectable(true);
    value_label.set_wrap(true);
    value_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    value_label.set_xalign(0.0);
    value_label.set_hexpand(true);
    row.append(&value_label);

    container.append(&row);
}

#[cfg(test)]
mod tests {
    use super::{Kind, Styled, block_caption, command, review_size, wording};

    #[test]
    fn only_arguments_with_line_breaks_enlarge_the_dialog() {
        for (argument, expected) in [("a b", (560, 420)), ("a\nb", (800, 500))] {
            let segments = command::segments(&["sh".into(), argument.into()]);
            assert_eq!(review_size(&segments), expected);
        }
    }

    #[test]
    fn block_caption_counts_every_line() {
        let text = Styled {
            text: "a\n\nb\n".into(),
            ..Styled::default()
        };
        assert_eq!(block_caption(2, &text), "Argument 2, 4 lines:");
    }

    #[test]
    fn wording_matches_kind() {
        assert_eq!(
            wording(Kind::Sudo),
            (
                "Administrator access requested",
                "Administrator access requested from:",
                "_Password",
            )
        );
        assert_eq!(
            wording(Kind::Ssh),
            (
                "SSH authentication requested",
                "SSH authentication requested from:",
                "_Passphrase",
            )
        );
    }
}

#[cfg(test)]
#[expect(
    unsafe_code,
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    reason = "tests redirect stdout through raw pipes and fail loudly on unexpected values"
)]
mod gtk_tests;
