#![windows_subsystem = "windows"]

mod convert;
mod data;
mod recorder;
mod system;
mod update;

use convert::Format;
use data::{Found, STORE, Snippet};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use update::Update;
use windows_reactor::*;

const HISTORY: usize = 50;
/// Alle 6 Stunden nach Updates sehen (in Takten zu 400 ms).
const UPDATE_EVERY: u32 = 6 * 60 * 60 * 1000 / 400;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Clipboard,
    Emoji,
    Unicode,
    Collection,
    Snippets,
    Settings,
    Recorder,
}

const PAGES: [(Page, &str, &str, Symbol); 7] = [
    (Page::Clipboard, "clip", "Zwischenablage", Symbol::Paste),
    (Page::Emoji, "emoji", "Emojis", Symbol::Emoji2),
    (Page::Unicode, "unicode", "Unicode-Zeichen", Symbol::Character),
    (Page::Collection, "list", "Meine Sammlung", Symbol::Favorite),
    (Page::Snippets, "snippets", "Textbausteine", Symbol::Edit),
    (Page::Recorder, "recorder", "Audio-Rekorder", Symbol::Microphone),
    (Page::Settings, "settings", "Einstellungen", Symbol::Setting),
];

#[derive(Clone)]
enum Message {
    Tick,
    Window(isize),
    Open(String),
    Search(String),
    First(String),
    Second(String),
    Pick(Option<usize>),
    Add,
    Delete,
    Clear,
    PcAudio(bool),
    Record,
    Play,
    OpenFolder,
    Format(Option<usize>),
    Converted(Result<(), String>),
    Autostart(bool),
    AutoUpdate(bool),
    CheckUpdate,
    /// Ergebnis der Suche; `true` = vom Nutzer angestoßen.
    Checked(Result<Option<Update>, String>, bool),
    Install,
    Installed(Result<(), String>),
}

struct Toolbox {
    page: Page,
    search: String,
    /// Eingabefelder: Sammlung nutzt nur `first`, Textbausteine beide.
    first: String,
    second: String,
    /// Ausgewählter Eintrag auf den beiden bearbeitbaren Seiten.
    selected: Option<usize>,
    status: String,
    history: Vec<String>,
    version: u32,
    clipboard: Option<arboard::Clipboard>,
    results: Vec<Found>,
    timer: ComponentTimer,
    ticks: u32,
    pc_audio: bool,
    level: f64,
    /// Aufnahmen, die gerade noch umgewandelt werden.
    converting: usize,
    autostart: bool,
    update: Option<Update>,
    update_status: String,
    installing: bool,
    /// Beim Start gefundene Updates dürfen sofort installiert werden.
    fresh_start: bool,
}

impl Toolbox {
    fn refresh(&mut self) {
        let query = self.search.to_lowercase();
        let matches = |text: &str| text.to_lowercase().contains(&query);
        let plain = |value: &String| Found { value: value.clone(), label: preview(value) };
        self.results = match self.page {
            Page::Emoji => data::search_emojis(&self.search),
            Page::Unicode => data::search_unicode(&self.search),
            Page::Settings => Vec::new(),
            Page::Recorder => recorder::list()
                .into_iter()
                .filter(|(name, _)| matches(name))
                .map(|(value, label)| Found { value, label })
                .collect(),
            Page::Clipboard => self.history.iter().filter(|t| matches(t)).map(plain).collect(),
            Page::Collection => {
                let store = STORE.lock().unwrap();
                store.collection.iter().filter(|t| matches(t)).map(plain).collect()
            }
            Page::Snippets => STORE.lock().unwrap().snippets.iter()
                .filter(|s| matches(&s.trigger) || matches(&s.text))
                .map(|s| Found {
                    value: s.trigger.clone(),
                    label: format!("{}    →    {}", s.trigger, preview(&s.text)),
                })
                .collect(),
        };
    }

    fn poll_clipboard(&mut self) {
        let version = system::clipboard_version();
        if version == self.version {
            return;
        }
        if system::clipboard_is_secret() {
            self.version = version;
            return;
        }
        let Some(clipboard) = self.clipboard.as_mut() else { return };
        match clipboard.get_text() {
            Ok(text) if !text.trim().is_empty() => {
                self.history.retain(|old| old != &text);
                self.history.insert(0, text);
                self.history.truncate(HISTORY);
                if self.page == Page::Clipboard {
                    self.refresh();
                }
            }
            // Gerade von einem anderen Programm belegt: beim nächsten Mal noch einmal.
            Err(arboard::Error::ClipboardOccupied) => return,
            _ => {}
        }
        self.version = version;
    }

    fn copy(&mut self, text: &str) {
        let ok = self.clipboard.as_mut().is_some_and(|c| c.set_text(text).is_ok());
        self.status = if ok {
            format!("Kopiert: {}   (einfügen mit Strg+V)", preview(text))
        } else {
            "Kopieren hat nicht geklappt, bitte noch einmal.".into()
        };
    }

    fn edit(&mut self, change: impl FnOnce(&mut data::Store)) {
        let mut store = STORE.lock().unwrap();
        change(&mut store);
        self.status = match data::save(&store) {
            Ok(()) => "Gespeichert.".into(),
            Err(error) => format!("Speichern fehlgeschlagen: {error}"),
        };
    }

    fn add(&mut self) {
        let (first, second) = (self.first.clone(), self.second.clone());
        match self.page {
            Page::Collection if !first.is_empty() => self.edit(|s| {
                if !s.collection.contains(&first) {
                    s.collection.push(first);
                }
            }),
            Page::Snippets if first.chars().count() >= 2 && !second.is_empty() => {
                self.edit(|s| {
                    let new = Snippet { trigger: first, text: second };
                    match s.snippets.iter_mut().find(|old| old.trigger == new.trigger) {
                        Some(old) => *old = new,
                        None => s.snippets.push(new),
                    }
                })
            }
            Page::Snippets => {
                self.status = "Kürzel (mindestens 2 Zeichen) und Text ausfüllen.".into();
                return;
            }
            _ => return,
        }
        self.first.clear();
        self.second.clear();
        self.selected = None;
        self.refresh();
    }

    fn selected_value(&self) -> Option<String> {
        self.selected.and_then(|i| self.results.get(i)).map(|f| f.value.clone())
    }

    /// Öffnet Ordner oder Datei mit dem Standardprogramm.
    fn explorer(&mut self, path: std::path::PathBuf) {
        if let Err(error) = std::process::Command::new("explorer").arg(path).spawn() {
            self.status = format!("Öffnen fehlgeschlagen: {error}");
        }
    }

    fn delete(&mut self) {
        let Some(value) = self.selected_value() else {
            self.status = "Erst einen Eintrag anklicken.".into();
            return;
        };
        match self.page {
            Page::Collection => self.edit(|s| s.collection.retain(|v| v != &value)),
            Page::Snippets => self.edit(|s| s.snippets.retain(|v| v.trigger != value)),
            Page::Recorder => {
                self.status = if system::recycle(&recorder::folder().join(&value)) {
                    "In den Papierkorb verschoben.".into()
                } else {
                    "Löschen hat nicht geklappt (läuft die Aufnahme noch?).".into()
                };
            }
            _ => return,
        }
        self.first.clear();
        self.second.clear();
        self.selected = None;
        self.refresh();
    }
}

impl Toolbox {
    fn stop_recording(&mut self, context: &ComponentContext<Self>) {
        let Some((wav, result)) = recorder::stop() else { return };
        let format = STORE.lock().unwrap().format;
        self.status = match result {
            Ok(()) if format == Format::Wav => "Aufnahme gespeichert.".into(),
            Ok(()) => "Wird umgewandelt…".into(),
            Err(ref error) => error.clone(),
        };
        // Bei einem Fehler bleibt die WAV-Datei, wie sie ist.
        if result.is_ok() && format != Format::Wav {
            self.converting += 1;
            let _ = context.spawn_background(move |_| {
                Message::Converted(convert::convert(&wav, format).map(drop))
            });
        }
        self.level = 0.0;
        self.refresh_recordings();
    }

    fn refresh_recordings(&mut self) {
        if self.page == Page::Recorder {
            self.selected = None;
            self.refresh();
        }
    }

    fn install(&mut self, context: &ComponentContext<Self>) {
        let Some(update) = self.update.clone() else { return };
        if recorder::is_recording() || self.converting > 0 {
            self.update_status = "Erst die Aufnahme stoppen, dann aktualisieren.".into();
            return;
        }
        if std::mem::replace(&mut self.installing, true) {
            return;
        }
        self.update_status = format!("Version {} wird geladen…", update.version);
        let visible = system::is_visible();
        let _ = context.spawn_background(move |_| Message::Installed(update::install(&update, visible)));
    }

    fn settings(&self, context: &mut ViewContext<Self>) -> View {
        let mut children: Vec<View> = vec![
            ToggleSwitch::new()
                .header("Mit Windows starten")
                .is_on(self.autostart)
                .on_toggled(context.callback(Message::Autostart))
                .into(),
            ToggleSwitch::new()
                .header("Updates beim Start automatisch installieren")
                .is_on(STORE.lock().unwrap().auto_update)
                .on_toggled(context.callback(Message::AutoUpdate))
                .into(),
            TextBlock::new().text(format!("Version {}", update::VERSION)).into(),
            Button::new()
                .on_click(context.message(Message::CheckUpdate))
                .content("Nach Updates suchen")
                .into(),
        ];
        if self.update.is_some() && !self.installing {
            children.push(
                Button::new()
                    .style(ButtonStyle::Accent)
                    .on_click(context.message(Message::Install))
                    .content("Jetzt installieren")
                    .into(),
            );
        }
        children.push(TextBlock::new().text(&self.update_status).into());
        StackPanel::new().spacing(16.0).children(children).into()
    }
}

fn check(context: &ComponentContext<Toolbox>, manual: bool) {
    let _ = context.spawn_background(move |_| Message::Checked(update::check(), manual));
}

/// Lange oder mehrzeilige Texte für die Liste kürzen.
fn preview(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(100) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn tick(context: &ComponentContext<Toolbox>) -> ComponentTimer {
    context.set_timeout(Duration::from_millis(400), Message::Tick)
}

impl Component for Toolbox {
    type Input = ();
    type Message = Message;

    fn create(_: &(), context: &ComponentContext<Self>) -> Self {
        let mut toolbox = Self {
            page: Page::Clipboard,
            search: String::new(),
            first: String::new(),
            second: String::new(),
            selected: None,
            status: "Strg+Alt+Leertaste holt die Toolbox nach vorne.".into(),
            history: Vec::new(),
            version: 0,
            clipboard: arboard::Clipboard::new().ok(),
            results: Vec::new(),
            timer: tick(context),
            ticks: 0,
            pc_audio: false,
            level: 0.0,
            converting: 0,
            autostart: system::autostart(),
            update: None,
            update_status: String::new(),
            installing: false,
            fresh_start: true,
        };
        toolbox.poll_clipboard();
        check(context, false);
        toolbox
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::Tick => {
                if system::WINDOW.load(Ordering::Relaxed) == 0 {
                    let _ = context.run_window(|w| Message::Window(w.as_raw() as isize));
                }
                self.poll_clipboard();
                if recorder::has_failed() {
                    self.stop_recording(context);
                } else if let Some((duration, level)) = recorder::progress() {
                    self.level = level;
                    self.status = format!("● Aufnahme läuft   {}", recorder::clock(duration));
                }
                self.timer = tick(context);
                self.ticks += 1;
                if self.ticks.is_multiple_of(UPDATE_EVERY) {
                    check(context, false);
                }
            }
            Message::Window(handle) => {
                let hidden = std::env::args().any(|a| a == "--hidden");
                system::adopt_window(handle as _, hidden);
            }
            Message::Autostart(on) => {
                if on != self.autostart && !system::set_autostart(on) {
                    self.status = "Autostart konnte nicht geändert werden.".into();
                }
                self.autostart = system::autostart();
            }
            Message::AutoUpdate(on) => {
                if STORE.lock().unwrap().auto_update != on {
                    self.edit(|s| s.auto_update = on);
                }
            }
            Message::CheckUpdate => {
                self.update_status = "Suche…".into();
                check(context, true);
            }
            Message::Checked(result, manual) => {
                let fresh = std::mem::take(&mut self.fresh_start);
                match result {
                    Ok(Some(update)) => {
                        self.update_status = format!("Version {} ist verfügbar.", update.version);
                        self.status = format!("{} (unter Einstellungen)", self.update_status);
                        self.update = Some(update);
                        if fresh && !manual && STORE.lock().unwrap().auto_update {
                            self.install(context);
                        }
                    }
                    Ok(None) => self.update_status = "Du hast die neueste Version.".into(),
                    Err(error) => self.update_status = error,
                }
            }
            Message::Install => self.install(context),
            Message::Installed(Ok(())) => {
                // Der Installer läuft; Platz machen, damit er die Dateien ersetzen kann.
                recorder::stop();
                system::remove_tray_icon();
                std::process::exit(0);
            }
            Message::Installed(Err(error)) => {
                self.installing = false;
                self.update_status = error;
            }
            Message::Open(tag) => {
                if let Some(page) = PAGES.iter().find(|p| p.1 == tag) {
                    self.page = page.0;
                    self.search.clear();
                    self.first.clear();
                    self.second.clear();
                    self.selected = None;
                    self.status.clear();
                    self.refresh();
                }
            }
            Message::Search(text) => {
                self.search = text;
                self.selected = None;
                self.refresh();
            }
            Message::First(text) => self.first = text,
            Message::Second(text) => self.second = text,
            Message::Pick(Some(index)) => {
                let Some(value) = self.results.get(index).map(|f| f.value.clone()) else { return };
                match self.page {
                    Page::Recorder => self.selected = Some(index),
                    Page::Snippets => {
                        self.selected = Some(index);
                        let store = STORE.lock().unwrap();
                        if let Some(s) = store.snippets.iter().find(|s| s.trigger == value) {
                            self.first = s.trigger.clone();
                            self.second = s.text.clone();
                        }
                    }
                    page => {
                        if page == Page::Collection {
                            self.selected = Some(index);
                        }
                        self.copy(&value);
                    }
                }
            }
            Message::Pick(None) => {}
            Message::Add => self.add(),
            Message::PcAudio(on) => self.pc_audio = on,
            Message::Record => {
                if recorder::is_recording() {
                    self.stop_recording(context);
                } else {
                    let name = format!("Aufnahme {}", system::timestamp());
                    self.status = match recorder::start(self.pc_audio, &name) {
                        Ok(()) => "● Aufnahme läuft   00:00:00".into(),
                        Err(error) => error,
                    };
                }
            }
            Message::Format(Some(index)) => {
                if let Some(&format) = Format::ALL.get(index)
                    && STORE.lock().unwrap().format != format
                {
                    self.edit(|s| s.format = format);
                }
            }
            Message::Format(None) => {}
            Message::Converted(result) => {
                self.converting = self.converting.saturating_sub(1);
                self.status = match result {
                    Ok(()) => "Aufnahme gespeichert.".into(),
                    Err(error) => error,
                };
                self.refresh_recordings();
            }
            Message::Play => match self.selected_value() {
                Some(name) => self.explorer(recorder::folder().join(name)),
                None => self.status = "Erst eine Aufnahme anklicken.".into(),
            },
            Message::OpenFolder => {
                let _ = std::fs::create_dir_all(recorder::folder());
                self.explorer(recorder::folder());
            }
            Message::Delete => self.delete(),
            Message::Clear => {
                self.history.clear();
                self.refresh();
            }
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        context.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .client_size(900.0, 640.0)
                .icon(system::icon_path().to_string_lossy().into_owned()),
        );

        let search = TextBox::new()
            .placeholder_text("Suchen…")
            .text(&self.search)
            .on_text_changed(context.callback(|t: Rc<str>| Message::Search(t.to_string())));

        let button = |label: &str, message: Message, style: ButtonStyle| {
            Button::new().style(style).on_click(context.message(message)).content(label)
        };
        let field = |hint: &str, value: &str, wrap: fn(String) -> Message| {
            TextBox::new()
                .placeholder_text(hint)
                .text(value)
                .on_text_changed(context.callback(move |t: Rc<str>| wrap(t.to_string())))
        };
        let row = |children: Vec<View>| {
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children(children)
        };

        let tools: View = match self.page {
            Page::Clipboard => row(vec![
                button("Verlauf leeren", Message::Clear, ButtonStyle::Default).into(),
            ])
            .into(),
            Page::Collection => row(vec![
                field("Neues Zeichen oder Trennzeichen", &self.first, Message::First).into(),
                button("Hinzufügen", Message::Add, ButtonStyle::Accent).into(),
                button("Löschen", Message::Delete, ButtonStyle::Default).into(),
            ])
            .into(),
            Page::Snippets => StackPanel::new()
                .spacing(8.0)
                .children((
                    field("Kürzel, z. B. ;adresse", &self.first, Message::First),
                    field("Text ({datum} und {zeit} gehen auch)", &self.second, Message::Second),
                    row(vec![
                        button("Speichern", Message::Add, ButtonStyle::Accent).into(),
                        button("Löschen", Message::Delete, ButtonStyle::Default).into(),
                    ]),
                ))
                .into(),
            Page::Recorder => {
                let recording = recorder::is_recording();
                let (label, style) = if recording {
                    ("■ Stopp", ButtonStyle::Default)
                } else {
                    ("● Aufnehmen", ButtonStyle::Accent)
                };
                StackPanel::new()
                    .spacing(8.0)
                    .children((
                        ToggleSwitch::new()
                            .header("Quelle")
                            .off_content("Mikrofon")
                            .on_content("PC-Ton (was du gerade hörst)")
                            .is_on(self.pc_audio)
                            .on_toggled(context.callback(Message::PcAudio)),
                        ComboBox::new()
                            .header("Format")
                            .items_source(["WAV (unkomprimiert)", "MP3", "OGG"])
                            .selected_index(Format::ALL.iter().position(|&f| f == STORE.lock().unwrap().format))
                            .on_selection_changed(context.callback(Message::Format)),
                        row(vec![
                            button(label, Message::Record, style).into(),
                            button("Abspielen", Message::Play, ButtonStyle::Default).into(),
                            button("Ordner öffnen", Message::OpenFolder, ButtonStyle::Default).into(),
                            button("Löschen", Message::Delete, ButtonStyle::Default).into(),
                        ]),
                        ProgressBar::new().maximum(100.0).value(self.level),
                    ))
                    .into()
            }
            _ => StackPanel::new().into(),
        };

        let list = ListView::new()
            .selection_mode(ListViewSelectionMode::Single)
            .selected_index(self.selected)
            .items(self.results.iter().map(|f| DataItem::new(f.value.clone(), &f.label)))
            .on_selection_changed(context.callback(Message::Pick));

        let title = PAGES.iter().find(|p| p.0 == self.page).map_or("", |p| p.2);
        let content = Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            .children((
                TextBlock::new().text(title).font_size(28.0),
                Border::new().grid_row(1).content(search),
                Border::new().grid_row(2).content(tools),
                Border::new()
                    .grid_row(3)
                    .background(ThemeBrush::CardBackground)
                    .border_brush(ThemeBrush::CardStroke)
                    .border_thickness(1.0)
                    .corner_radius(8.0)
                    .padding(4.0)
                    .content(list),
                Border::new().grid_row(4).content(TextBlock::new().text(&self.status)),
            ));

        let content: View = if self.page == Page::Settings {
            StackPanel::new()
                .spacing(16.0)
                .children((TextBlock::new().text(title).font_size(28.0), self.settings(context)))
                .into()
        } else {
            content.into()
        };

        let items: Vec<View> = PAGES
            .iter()
            .map(|&(page, tag, name, icon)| {
                NavigationViewItem::new()
                    .tag(tag)
                    .icon(icon)
                    .is_selected(page == self.page)
                    .content(name)
                    .into()
            })
            .collect();

        let navigation = NavigationView::new()
            .is_settings_visible(false)
            .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .open_pane_length(220.0)
            .menu_items(items)
            .on_selected_tag_changed(context.callback(|tag: Option<Rc<str>>| {
                Message::Open(tag.map(|t| t.to_string()).unwrap_or_default())
            }))
            .content(Border::new().padding(24.0).content(content));

        context.window_frame("Toolbox", navigation)
    }
}

fn main() {
    if !system::first_instance() {
        return;
    }
    let _ = std::fs::create_dir_all(data::folder());
    let _ = std::fs::write(system::icon_path(), include_bytes!("../assets/toolbox.ico"));
    system::start_hooks();
    App::run_component::<Toolbox>(()).unwrap();
}
