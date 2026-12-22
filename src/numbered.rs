//! A selectable label with a line number beside each real line break.
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Debug, Default)]
    pub struct NumberedLines {
        pub code: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NumberedLines {
        const NAME: &'static str = "AskpassNumberedLines";
        type Type = super::NumberedLines;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for NumberedLines {
        fn constructed(&self) {
            self.parent_constructed();
            self.code.set_parent(&*self.obj());
        }

        fn dispose(&self) {
            self.code.unparent();
        }
    }

    impl WidgetImpl for NumberedLines {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let gutter = self.obj().gutter_width();
            if orientation == gtk::Orientation::Horizontal {
                let (minimum, natural, minimum_baseline, natural_baseline) =
                    self.code.measure(orientation, for_size);
                (
                    minimum + gutter,
                    natural + gutter,
                    minimum_baseline,
                    natural_baseline,
                )
            } else {
                // A negative size means any width.
                let code_width = (for_size - gutter).max(-1);
                self.code.measure(orientation, code_width)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let gutter = self.obj().gutter_width();
            let area = gtk::Allocation::new(gutter, 0, width - gutter, height);
            self.code.size_allocate(&area, baseline);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let digits = widget.digits();
            let mut color = self.code.color();
            color.set_alpha(0.55);
            for (index, baseline) in widget.line_baselines().into_iter().enumerate() {
                let number = format!("{:>digits$}", index + 1);
                let number = self.code.create_pango_layout(Some(&number));
                snapshot.save();
                snapshot.translate(&gtk::graphene::Point::new(
                    0.0,
                    pixels(baseline - number.baseline()),
                ));
                snapshot.append_layout(&number, &color);
                snapshot.restore();
            }
            self.parent_snapshot(snapshot);
        }
    }

    #[expect(clippy::cast_precision_loss, reason = "screen coordinates are small")]
    fn pixels(pango_units: i32) -> f32 {
        pango_units as f32 / gtk::pango::SCALE as f32
    }
}

glib::wrapper! {
    pub struct NumberedLines(ObjectSubclass<imp::NumberedLines>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl NumberedLines {
    /// Wrap a label. Wrapped text stays right of the numbers, so a real line
    /// break cannot pass for wrapping, or wrapping for a line break.
    pub fn new(configure: impl FnOnce(&gtk::Label)) -> Self {
        let lines: Self = glib::Object::new();
        configure(&lines.code());
        // Keep the text at the top, where line_baselines measures from.
        lines.code().set_yalign(0.0);
        lines
    }

    pub fn code(&self) -> gtk::Label {
        self.imp().code.clone()
    }

    fn digits(&self) -> usize {
        self.code().text().split('\n').count().to_string().len()
    }

    /// Room for the widest number and two spaces, in the label's own font.
    pub fn gutter_width(&self) -> i32 {
        let gutter = format!("{}  ", "0".repeat(self.digits()));
        let layout = self.code().create_pango_layout(Some(&gutter));
        layout.pixel_size().0
    }

    /// Baseline of the first row of each line, in Pango units from the top.
    pub fn line_baselines(&self) -> Vec<i32> {
        let code = self.code();
        let layout = code.layout();
        let mut rows = layout.iter();
        let mut baselines = Vec::new();
        loop {
            if rows
                .line_readonly()
                .is_some_and(|row| row.is_paragraph_start())
            {
                baselines.push(rows.baseline());
            }
            if !rows.next_line() {
                return baselines;
            }
        }
    }
}
