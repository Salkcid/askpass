//! Display tests run explicitly and isolate GTK and stdout in child processes.
use super::*;
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PASSWORD: &str = "sëcret<&%_test";
/// Driver ticks to wait for GTK to repaint before reading rendered colors.
const REPAINT_TICKS: u32 = 5;
const TEST_NAME: &str = "gtk_tests::dialog_contracts";

struct PasswordPipe {
    saved_stdout: OwnedFd,
    reader: std::fs::File,
}

impl PasswordPipe {
    fn new() -> Self {
        let mut fds = [-1; 2];
        // SAFETY: pipe2 writes two owned descriptors into fds; dup copies stdout.
        let (reader, writer, saved_stdout) = unsafe {
            assert_eq!(libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC), 0);
            let saved = libc::fcntl(libc::STDOUT_FILENO, libc::F_DUPFD_CLOEXEC, 3);
            assert!(saved >= 0);
            (
                std::fs::File::from_raw_fd(fds[0]),
                OwnedFd::from_raw_fd(fds[1]),
                OwnedFd::from_raw_fd(saved),
            )
        };
        assert_eq!(
            // SAFETY: both descriptors are valid; this occurs only in an isolated child.
            unsafe { libc::dup2(writer.as_raw_fd(), libc::STDOUT_FILENO) },
            libc::STDOUT_FILENO
        );
        Self {
            saved_stdout,
            reader,
        }
    }

    fn restore(&self) {
        assert_eq!(
            // SAFETY: saved_stdout remains owned and valid throughout this guard's life.
            unsafe { libc::dup2(self.saved_stdout.as_raw_fd(), libc::STDOUT_FILENO) },
            libc::STDOUT_FILENO
        );
    }

    fn output(&mut self) -> Vec<u8> {
        self.restore();
        let mut output = Vec::new();
        self.reader.read_to_end(&mut output).unwrap();
        output
    }
}

impl Drop for PasswordPipe {
    fn drop(&mut self) {
        self.restore();
    }
}

fn request(scenario: &str) -> Vec<OsString> {
    let long = scenario.starts_with("layout") && scenario != "layout-ssh";
    let reason = if long {
        "<b>literal</b>\nRequested by: _é<&%\n".repeat(150)
    } else {
        "<b>literal</b>\nRequested by: _é<&%".into()
    };
    let argument = if long {
        "a b\\c\t\n<&%é".repeat(200)
    } else {
        format!("a b\\c\t\n{}\n<&%é", "wrapped ".repeat(20))
    };
    let mut args: Vec<OsString> = [
        "--review",
        "--reason",
        &reason,
        "--command-arg",
        "/bin/true",
        "--command-arg",
        &argument,
        "--command-arg",
        "",
        "--command-arg",
        "<b>\t_é",
        "--working-directory",
        "/tmp/<b>_é&%",
        "--requesting-user",
        "alice_<&%",
        "--requesting-uid",
        "1000",
        "--run-as-user",
        "root_<&%",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if scenario == "layout-ssh" {
        args.truncate(args.len() - 2);
        args.extend(
            [
                "--kind",
                "ssh",
                "--prompt",
                "Enter passphrase for key '/home/alice/.ssh/<b>_id'%&: ",
                "--prompt-process",
                "77:/nix/store/x-openssh/bin/ssh",
            ]
            .into_iter()
            .map(OsString::from),
        );
    }
    if long {
        args.extend(
            ["--origin", "42:/bin/a:b", "--origin", "1:/sbin/init"]
                .into_iter()
                .map(OsString::from),
        );
    }
    args
}

fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut result = vec![widget.clone()];
    let mut child = widget.first_child();
    while let Some(widget) = child {
        result.extend(descendants(&widget));
        child = widget.next_sibling();
    }
    // GTK can unparent collapsed expander contents from its widget hierarchy.
    if let Some(expander) = widget.downcast_ref::<gtk::Expander>()
        && let Some(child) = expander.child()
        && !result.contains(&child)
    {
        result.extend(descendants(&child));
    }
    result
}

fn button(widgets: &[gtk::Widget], text: &str) -> gtk::Button {
    widgets
        .iter()
        .filter_map(|widget| widget.clone().downcast::<gtk::Button>().ok())
        .find(|button| button.label().as_deref() == Some(text))
        .unwrap()
}

/// The command is shown whole: labels for inline arguments, and numbered lines
/// for each argument with line breaks, with escapes colored in both.
fn assert_command(
    window: &gtk::Window,
    widgets: &[gtk::Widget],
    labels: &[gtk::Label],
    review: &Review,
) {
    let mut blocks = widgets
        .iter()
        .filter_map(|widget| widget.clone().downcast::<numbered::NumberedLines>().ok());
    for segment in command::segments(&review.command) {
        let (label, styled) = match segment {
            Segment::Inline(styled) => {
                let label = labels
                    .iter()
                    .find(|label| label.text().as_str() == styled.text)
                    .unwrap();
                (label.clone(), styled)
            }
            Segment::Block { index, text } => {
                let caption = block_caption(index, &text);
                assert!(labels.iter().any(|label| label.text() == caption));
                let block = blocks.next().unwrap();
                assert_numbers(window, &block, &text);
                (block.code(), text)
            }
        };
        assert_code(&label, &styled);
    }
    assert!(blocks.next().is_none());
}

fn assert_code(label: &gtk::Label, styled: &Styled) {
    assert_eq!(label.text().as_str(), styled.text);
    assert!(label.has_css_class("monospace"));
    assert!(label.is_selectable());
    assert!(label.wraps());
    assert!(!label.uses_markup());
    assert!(!label.uses_underline());
    assert_eq!(label.ellipsize(), gtk::pango::EllipsizeMode::None);
    // Every row fits in the label, so nothing is clipped.
    assert!(label.height() >= label.layout().pixel_size().1);
    assert!(label.width() >= label.layout().pixel_size().0);
    let color = gtk::pango::Color::parse(ESCAPE_COLOR).unwrap();
    let colored: Vec<_> = label
        .attributes()
        .unwrap()
        .attributes()
        .iter()
        .map(|attribute| {
            let shown = attribute
                .downcast_ref::<gtk::pango::AttrColor>()
                .unwrap()
                .color();
            assert_eq!(shown.to_str(), color.to_str());
            attribute.start_index() as usize..attribute.end_index() as usize
        })
        .collect();
    assert_eq!(colored, styled.escapes);
}

/// Each line has a number left of its first row, and wrapped rows have none.
fn assert_numbers(window: &gtk::Window, block: &numbered::NumberedLines, text: &Styled) {
    let code = block.code();
    let gutter = block.gutter_width();
    let left = code
        .compute_point(block, &gtk::graphene::Point::zero())
        .unwrap();
    assert!((f64::from(left.x()) - f64::from(gutter)).abs() < 0.5);
    assert!(code.height() <= block.height());
    let lines = text.text.split('\n').count();
    assert_eq!(block.line_baselines().len(), lines);
    // The widest number and two spaces fit left of the code.
    let widest = code.create_pango_layout(Some(&format!("{lines}  ")));
    assert_eq!(gutter, widest.pixel_size().0);
    let layout = code.layout();
    let rows = layout.line_count();
    if text.text.contains("wrapped") {
        assert!(rows > i32::try_from(lines).unwrap());
    }

    let (horizontal, vertical) = (gtk::Orientation::Horizontal, gtk::Orientation::Vertical);
    // Measured sizes include the block's own margins.
    let across = block.margin_start() + block.margin_end();
    let down = block.margin_top() + block.margin_bottom();
    let (minimum, natural, ..) = code.measure(horizontal, -1);
    assert_eq!(
        block.measure(horizontal, -1),
        (minimum + gutter + across, natural + gutter + across, -1, -1)
    );
    for (width, code_width) in [(-1, -1), (block.width() + across, code.width())] {
        let (minimum, natural, ..) = code.measure(vertical, code_width);
        let (block_minimum, block_natural, ..) = block.measure(vertical, width);
        assert_eq!(
            (block_minimum, block_natural),
            (minimum + down, natural + down)
        );
    }
    let discarded = numbered::NumberedLines::new(|_| ()).code();
    assert!(discarded.parent().is_none());

    let (stride, pixels) = render(window, block);
    let gutter = usize::try_from(gutter).unwrap();
    let mut iter = layout.iter();
    for _ in 0..rows {
        let (_, extents) = iter.line_extents();
        let to_pixels = |units: i32| usize::try_from(units / gtk::pango::SCALE).unwrap();
        let painted = (to_pixels(extents.y()) + 2..to_pixels(extents.y() + extents.height()) - 2)
            .any(|y| {
                pixels
                    .iter()
                    .skip(y * stride)
                    .take(gutter)
                    .any(|[alpha, ..]| *alpha > 100)
            });
        assert_eq!(painted, iter.line_readonly().unwrap().is_paragraph_start());
        iter.next_line();
    }
}

fn assert_layout(window: &gtk::Window, widgets: &[gtk::Widget], review: &Review) {
    let (title, heading, secret_label) = wording(review.kind);
    assert_eq!(window.title().as_deref(), Some(title));
    assert!(window.is_resizable());
    assert_eq!(
        window.application().unwrap().application_id().as_deref(),
        Some("org.askpass.Review")
    );
    assert_eq!(
        gtk::Settings::default()
            .unwrap()
            .gtk_interface_color_scheme(),
        gtk::InterfaceColorScheme::Dark
    );
    let labels: Vec<gtk::Label> = widgets
        .iter()
        .filter_map(|widget| widget.clone().downcast::<gtk::Label>().ok())
        .collect();
    assert!(labels.iter().any(|label| label.text() == heading));
    for (row, present) in [
        ("Run as:", review.run_as_user.is_some()),
        ("SSH prompt:", review.prompt.is_some()),
        ("Prompted by:", review.prompt_process.is_some()),
    ] {
        assert_eq!(
            labels.iter().any(|label| label.text() == row),
            present,
            "{row}"
        );
    }
    let prompt_process = review.prompt_process.as_ref().map(format_origin);
    for text in [
        Some(&review.reason),
        Some(&review.working_directory),
        Some(&review.requesting_user),
        review.run_as_user.as_ref(),
        review.prompt.as_ref(),
        prompt_process.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        let label = labels
            .iter()
            .find(|label| label.text().as_str() == text)
            .unwrap();
        assert!(!label.uses_markup());
        assert!(!label.uses_underline());
        assert!(label.is_selectable());
        assert!(label.wraps());
        assert_eq!(label.ellipsize(), gtk::pango::EllipsizeMode::None);
    }
    assert_command(window, widgets, &labels, review);
    let expander = widgets
        .iter()
        .find_map(|widget| widget.clone().downcast::<gtk::Expander>().ok())
        .unwrap();
    assert!(!expander.is_expanded());
    assert!(
        labels
            .iter()
            .any(|label| label.text() == "Request details are supplied by the caller.")
    );
    let origins = if review.origins.is_empty() {
        "Unavailable"
    } else {
        "PID 42: \"/bin/a:b\"\nPID 1: \"/sbin/init\""
    };
    assert!(labels.iter().any(|label| label.text() == origins));
    assert!(labels.iter().any(|label| label.text() == "1000"));
    let password = widgets
        .iter()
        .find_map(|widget| widget.clone().downcast::<gtk::PasswordEntry>().ok())
        .unwrap();
    assert!(!password.shows_peek_icon());
    let focus = gtk::prelude::GtkWindowExt::focus(window).unwrap();
    assert!(focus == password || focus.is_ancestor(&password));
    let mnemonic = labels
        .iter()
        .find(|label| label.label() == secret_label)
        .unwrap();
    assert_eq!(mnemonic.mnemonic_widget(), Some(password.clone().upcast()));
    let scroll = widgets
        .iter()
        .find_map(|widget| widget.clone().downcast::<gtk::ScrolledWindow>().ok())
        .unwrap();
    assert!(!password.is_ancestor(&scroll));
    assert!(!button(widgets, "Authorize").is_ancestor(&scroll));
    assert!(!button(widgets, "Cancel").is_ancestor(&scroll));
    for widget in [
        password.upcast::<gtk::Widget>(),
        button(widgets, "Authorize").upcast(),
        button(widgets, "Cancel").upcast(),
    ] {
        let bounds = widget.compute_bounds(window).unwrap();
        assert!(bounds.width() > 0.0 && bounds.height() > 0.0);
        assert!(
            bounds.y() >= 0.0
                && f64::from(bounds.y() + bounds.height()) <= f64::from(window.height()) + 1.0
        );
    }
    let adjustment = scroll.vadjustment();
    if review.reason.len() > 1000 {
        assert!(
            adjustment.upper() > adjustment.page_size(),
            "long content must scroll"
        );
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
        assert!(adjustment.value() > 0.0);
    } else {
        assert!(
            adjustment.upper() <= adjustment.page_size(),
            "a short request must fit without scrolling"
        );
    }
}

/// A widget as rendered: pixels per row, and each pixel as alpha, red, green, blue.
fn render(window: &gtk::Window, widget: &impl IsA<gtk::Widget>) -> (usize, Vec<[u8; 4]>) {
    let snapshot = gtk::Snapshot::new();
    let (width, height) = (widget.width(), widget.height());
    // Fix the texture's origin and size at the widget's own.
    let bounds = gtk::graphene::Rect::new(0.0, 0.0, 1.0, 1.0);
    snapshot.append_color(&gtk::gdk::RGBA::TRANSPARENT, &bounds);
    gtk::WidgetPaintable::new(Some(widget)).snapshot(
        &snapshot,
        f64::from(width),
        f64::from(height),
    );
    let texture = window
        .renderer()
        .unwrap()
        .render_texture(snapshot.to_node().unwrap(), None);
    let columns = usize::try_from(texture.width()).unwrap();
    let mut bytes = vec![0; columns * 4 * usize::try_from(texture.height()).unwrap()];
    texture.download(&mut bytes, columns * 4);
    // The default download format is native-endian ARGB.
    let pixels = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| u32::from_ne_bytes(*pixel).to_be_bytes())
        .collect();
    (columns, pixels)
}

/// Average red, green, and blue of the Authorize button, as rendered.
fn authorize_color(window: &gtk::Window, authorize: &gtk::Button) -> [u64; 3] {
    let (_, pixels) = render(window, authorize);
    let mut sum = [0; 3];
    for [_, red, green, blue] in &pixels {
        sum[0] += u64::from(*red);
        sum[1] += u64::from(*green);
        sum[2] += u64::from(*blue);
    }
    let count = u64::try_from(pixels.len()).unwrap();
    sum.map(|channel| channel / count)
}

/// Before anything is typed, SSH is already purple in the heading and the
/// disabled button, while sudo keeps the theme's neutral colors for both.
fn assert_opening_colors(
    window: &gtk::Window,
    widgets: &[gtk::Widget],
    authorize: &gtk::Button,
    kind: Kind,
) {
    let heading = widgets
        .iter()
        .find(|widget| widget.has_css_class("request-heading"))
        .unwrap()
        .color();
    let heading_purple = heading.green() + 0.1 < heading.red().min(heading.blue());
    let [red, green, blue] = authorize_color(window, authorize);
    let button_purple = green + 10 < red.min(blue);
    assert_eq!(
        (heading_purple, button_purple),
        (kind == Kind::Ssh, kind == Kind::Ssh),
        "{kind:?}: {heading:?}, {red} {green} {blue}"
    );
}

fn run_scenario(scenario: &str) {
    let args = request(scenario);
    let review = parse_review(args.clone()).unwrap();
    let mut pipe = PasswordPipe::new();
    // SAFETY: stdout is now a valid pipe descriptor.
    let limit = unsafe { libc::fpathconf(libc::STDOUT_FILENO, libc::_PC_PIPE_BUF) };
    let limit = usize::try_from(limit).unwrap();
    assert!(limit > 0);
    let scenario_for_driver = scenario.to_owned();
    let exercised = Rc::new(Cell::new(false));
    let exercised_for_driver = exercised.clone();
    let mut stage = 0;
    let mut repaints = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut drive = move || {
        assert!(Instant::now() < deadline, "dialog did not become usable");
        let Some(window) = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Window>().ok())
        else {
            return gtk::glib::ControlFlow::Continue;
        };
        if !window.is_mapped() || window.height() == 0 {
            return gtk::glib::ControlFlow::Continue;
        }
        let widgets = descendants(window.upcast_ref());
        let password = widgets
            .iter()
            .find_map(|widget| widget.clone().downcast::<gtk::PasswordEntry>().ok())
            .unwrap();
        let authorize = button(&widgets, "Authorize");
        let checks_colors = matches!(scenario_for_driver.as_str(), "cancel" | "layout-ssh");
        if repaints <= REPAINT_TICKS {
            assert_layout(&window, &widgets, &review);
            assert!(!authorize.is_sensitive());
            if checks_colors {
                // Let GTK paint the dialog as it opens, with an empty field.
                if repaints < REPAINT_TICKS {
                    repaints += 1;
                    return gtk::glib::ControlFlow::Continue;
                }
                assert_opening_colors(&window, &widgets, &authorize, review.kind);
            }
        }
        if scenario_for_driver == "empty" && stage == 0 {
            password.emit_activate();
            // Even a directly emitted click must be guarded against empty input.
            authorize.emit_clicked();
            stage = 1;
            return gtk::glib::ControlFlow::Continue;
        }
        if repaints <= REPAINT_TICKS {
            password.set_text(PASSWORD);
            assert!(authorize.is_sensitive());
            password.set_text("");
            assert!(!authorize.is_sensitive());
            password.set_text(PASSWORD);
        }
        if checks_colors {
            // Let GTK restyle and repaint the button now that it is enabled.
            if repaints < 2 * REPAINT_TICKS {
                repaints += 1;
                return gtk::glib::ControlFlow::Continue;
            }
            let [red, green, blue] = authorize_color(&window, &authorize);
            // Sudo keeps the theme's blue, where red is the weakest channel;
            // SSH is purple, where green is.
            let expected = match review.kind {
                Kind::Sudo => red < green && green < blue,
                Kind::Ssh => green < red && red < blue,
            };
            assert!(expected, "{:?}: {red} {green} {blue}", review.kind);
        }
        match scenario_for_driver.as_str() {
            "authorize" | "broken-pipe" => authorize.emit_clicked(),
            "enter" => password.emit_activate(),
            "oversized" => {
                password.set_text(&"x".repeat(limit));
                authorize.emit_clicked();
            }
            "cancel" | "empty" | "layout" | "layout-scaled" | "layout-ssh" => {
                button(&widgets, "Cancel").emit_clicked();
            }
            "escape" => {
                let controllers = window.observe_controllers();
                let keys = (0..controllers.n_items())
                    .find_map(|index| {
                        controllers
                            .item(index)
                            .unwrap()
                            .downcast::<gtk::EventControllerKey>()
                            .ok()
                    })
                    .unwrap();
                assert!(!keys.emit_by_name::<bool>(
                    "key-pressed",
                    &[&gtk::gdk::Key::a, &0u32, &gtk::gdk::ModifierType::empty()]
                ));
                assert!(keys.emit_by_name::<bool>(
                    "key-pressed",
                    &[
                        &gtk::gdk::Key::Escape,
                        &0u32,
                        &gtk::gdk::ModifierType::empty()
                    ]
                ));
            }
            "close" => window.close(),
            _ => panic!("unknown scenario"),
        }
        if matches!(
            scenario_for_driver.as_str(),
            "authorize" | "enter" | "oversized" | "broken-pipe"
        ) {
            assert!(password.text().is_empty());
        }
        exercised_for_driver.set(true);
        gtk::glib::ControlFlow::Break
    };
    // Report assertions through Rust's test harness, rather than unwinding across
    // GLib's C callback boundary (which aborts the process).
    let failure = Rc::new(std::cell::RefCell::new(None));
    let failure_for_driver = failure.clone();
    gtk::glib::timeout_add_local(
        Duration::from_millis(50),
        move || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut drive)) {
            Ok(flow) => flow,
            Err(error) => {
                *failure_for_driver.borrow_mut() = Some(error);
                for window in gtk::Window::list_toplevels() {
                    if let Ok(window) = window.downcast::<gtk::Window>() {
                        window.application().unwrap().quit();
                    }
                }
                gtk::glib::ControlFlow::Break
            }
        },
    );

    // Closing the sole reader exercises a failure after startup validation succeeds.
    // Retain a harmless replacement file so the stdout guard can still restore itself.
    if scenario == "broken-pipe" {
        pipe.reader = std::fs::File::open("/dev/null").unwrap();
    }
    if scenario == "layout-scaled" {
        gtk::gdk::set_allowed_backends("wayland");
        gtk::init().unwrap();
        gtk::Settings::default()
            .unwrap()
            .set_gtk_font_name(Some("Sans 20"));
    }
    let status = run(args);
    let output = pipe.output();
    if let Some(error) = failure.borrow_mut().take() {
        std::panic::resume_unwind(error);
    }
    assert!(exercised.get(), "dialog was never exercised");
    if matches!(scenario, "authorize" | "enter") {
        assert_eq!(status, std::process::ExitCode::SUCCESS);
        assert_eq!(output, format!("{PASSWORD}\n").as_bytes());
    } else {
        assert_eq!(status, std::process::ExitCode::FAILURE);
        assert!(
            output.is_empty(),
            "cancellation/failure leaked password bytes"
        );
    }
}

#[test]
#[ignore = "requires a Wayland display; see README testing instructions"]
fn dialog_contracts() {
    if let Ok(scenario) = std::env::var("ASKPASS_TEST_SCENARIO") {
        run_scenario(&scenario);
        return;
    }
    for scenario in [
        "authorize",
        "enter",
        "empty",
        "cancel",
        "escape",
        "close",
        "oversized",
        "broken-pipe",
        "layout",
        "layout-scaled",
        "layout-ssh",
    ] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", TEST_NAME, "--nocapture"])
            .env("ASKPASS_TEST_SCENARIO", scenario)
            .env("GDK_BACKEND", "wayland")
            .env("GTK_A11Y", "none")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                child.kill().unwrap();
                let output = child.wait_with_output().unwrap();
                panic!("{scenario} timed out: {output:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{scenario}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains(PASSWORD), "password appeared on stderr");
        if matches!(scenario, "oversized" | "broken-pipe") {
            assert!(stderr.contains("could not write password to stdout"));
        }
    }
}
