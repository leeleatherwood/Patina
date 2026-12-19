//! Each frame: the shortcuts, the panels and the dock laid out, the windows, and the actions
//! applied; what the vehicle or a log reads now; the settings kept between runs.

use eframe::egui::{self, CornerRadius, Key, KeyboardShortcut, Modifiers, RichText, Stroke, Ui};
use egui_dock::DockArea;

use super::{Action, App, KEEP_INTERFACE, KEEP_SETTINGS, Pane, log::LogTab, tabs::Tabs};
use crate::{
    model::Readings,
    theme::{self, Palette},
};

impl App {
    /// Where the engine is now, by quantity: what a streaming vehicle reads, on any page; with
    /// none streaming, what a log reads at its cursor (one playing before one paused).
    fn readings(&self) -> Readings {
        let mut r = Readings::new();
        for tab in self.all_panes() {
            if let Pane::Scan(s) = tab {
                s.readings(&mut r);
            }
        }
        if r.is_empty() {
            // A log playing first, then any open one.
            let logs: Vec<&LogTab> = self.all_panes().filter_map(|t| if let Pane::Log(l) = t { Some(&**l) } else { None }).collect();
            for l in logs.iter().filter(|l| l.playing()).chain(logs.iter().filter(|l| !l.playing())) {
                l.readings(&mut r);
            }
        }
        crate::model::derive(&mut r, self.cylinders);
        r
    }

    /// Play every log on, on every page; true while one is playing.
    fn tick_logs(&mut self) -> bool {
        let mut playing = false;
        let docks = std::iter::once(&mut self.dock).chain(self.pages.iter_mut().map(|p| &mut p.dock));
        for dock in docks {
            for (_, tab) in dock.iter_all_tabs_mut() {
                if let Pane::Log(l) = tab {
                    playing |= l.tick();
                }
            }
        }
        playing
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, KEEP_SETTINGS, &self.interface_settings);
        eframe::set_value(storage, KEEP_INTERFACE, &self.last_interface);
        self.save_pages();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        {
            let s = self.engine.session();
            self.model.refresh(&s);
        }
        let title = match &self.project {
            Some(p) => format!("{} · {} — Patina", p.name(), p.variant),
            None => "Patina".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if !self.started {
            self.started = true;
            self.rebase();
            self.load_pages();
            if self.all_panes().next().is_none() {
                if let Some(first) = self.first_table() {
                    self.open(&first, None);
                }
            }
        }
        let mut actions = Vec::new();

        // Shortcuts that work anywhere.
        let (undo, redo, redo2, open, save) = ui.input_mut(|i| {
            (
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::O)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S)),
            )
        });
        if save {
            self.open_save_dialog();
        }
        if undo {
            actions.push(Action::Undo);
        }
        if redo || redo2 {
            actions.push(Action::Redo);
        }
        if open {
            if self.project.is_some() || self.model.tables.is_empty() {
                self.open_project_dialog(&ctx);
            } else {
                self.open_tables_file();
            }
        }

        self.menu(ui, &mut actions);
        self.status_bar(ui);
        self.page_strip(ui);
        if self.show_history {
            self.history(ui, &mut actions);
        }
        self.tree(ui, &mut actions);
        if self.show_props {
            self.properties(ui);
        }
        let pal = self.pal;
        if self.tick_logs() {
            ctx.request_repaint();
        }
        let live = self.readings();
        if !live.is_empty() {
            // The scan tool may be behind another tab; the tables still follow the engine.
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.dock.iter_all_tabs().next().is_none() {
                empty_state(ui, &pal);
                return;
            }
            let mut style = egui_dock::Style::from_egui(ui.style());
            style.main_surface_border_stroke = Stroke::NONE;
            style.main_surface_border_rounding = CornerRadius::ZERO;
            style.tab_bar.bg_fill = pal.panel;
            style.tab_bar.hline_color = pal.border;
            style.tab.tab_body.bg_fill = pal.editor;
            style.tab.tab_body.stroke = Stroke::NONE;
            style.tab.active.bg_fill = pal.editor;
            style.tab.active.text_color = pal.text;
            style.tab.focused.bg_fill = pal.editor;
            style.tab.focused.text_color = pal.text;
            style.tab.inactive.bg_fill = pal.panel;
            style.tab.inactive.text_color = pal.text_weak;
            style.tab.hovered.bg_fill = pal.surface;
            style.tab.hovered.text_color = pal.text;
            let mut viewer = Tabs { model: &self.model, pal: &pal, me: self.me, live: &live, actions: &mut actions };
            DockArea::new(&mut self.dock)
                .style(style)
                .show_add_buttons(false)
                .show_leaf_collapse_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_inside(ui, &mut viewer);
        });
        self.windows(&ctx);
        self.page_window(&ctx);
        self.project_windows(&ctx, &mut actions);
        if !actions.is_empty() {
            self.apply(&ctx, actions);
            ctx.request_repaint();
        }
    }
}

fn empty_state(ui: &mut Ui, pal: &Palette) {
    ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, pal.editor);
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        ui.label(RichText::new("No table open").font(theme::strong(16.0)).color(pal.text));
        ui.add_space(4.0);
        ui.label(RichText::new("Choose a table on the left, or start with Flash › Read Vehicle… or File › Load project… (Ctrl+O).").color(pal.text_weak));
    });
}
