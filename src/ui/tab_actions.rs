use std::cell::Cell;

use adw::prelude::*;

pub(super) struct TabActions {
    pub(super) row: adw::ActionRow,
    pub(super) apply: gtk::Button,
    pub(super) cancel: gtk::Button,
    pub(super) reset: gtk::Button,
    dirty: Cell<bool>,
    busy: Cell<bool>,
    reset_available: Cell<bool>,
}

impl TabActions {
    pub(super) fn new() -> Self {
        let row = adw::ActionRow::builder().title("Changes").build();
        let button = |label| {
            gtk::Button::builder()
                .label(label)
                .valign(gtk::Align::Center)
                .sensitive(false)
                .build()
        };
        let apply = button("Apply");
        let cancel = button("Cancel");
        let reset = button("Reset defaults");
        reset.set_tooltip_text(Some("No defaults for this tab in default.ini"));
        row.add_suffix(&reset);
        row.add_suffix(&cancel);
        row.add_suffix(&apply);
        Self {
            row,
            apply,
            cancel,
            reset,
            dirty: Cell::new(false),
            busy: Cell::new(false),
            reset_available: Cell::new(false),
        }
    }

    pub(super) fn update(&self, dirty: bool, busy: bool) {
        self.dirty.set(dirty);
        self.busy.set(busy);
        self.apply.set_sensitive(dirty && !busy);
        self.cancel.set_sensitive(dirty && !busy);
        self.reset
            .set_sensitive(self.reset_available.get() && !busy);
        self.row.set_subtitle(if busy {
            "Updating the camera…"
        } else if dirty {
            "Previewing changes"
        } else {
            ""
        });
    }

    pub(super) fn set_reset_available(&self, available: bool) {
        self.reset_available.set(available);
        self.reset.set_tooltip_text(Some(if available {
            "Preview values from default.ini"
        } else {
            "No defaults for this tab in default.ini"
        }));
        self.reset.set_sensitive(available && !self.busy.get());
    }

    pub(super) fn has_pending(&self) -> bool {
        self.dirty.get() || self.busy.get()
    }
}
