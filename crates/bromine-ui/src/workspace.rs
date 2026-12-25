//! The workspace: one tab per open document.
//!
//! The workspace owns the list of open documents and which one is visible. Each
//! document is an entity for its own kind of view, so a tab keeps its own sort,
//! search, or scroll state; switching tabs never reloads a file.

use std::path::{Path, PathBuf};

use bromine_core::{Document, Format, Location, load_document};
use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, PathPromptOptions, Render, SharedString, Stateful, Window, actions, div,
    prelude::*, px,
};

use crate::csv_grid::CsvGrid;
use crate::json_view::JsonView;
use crate::markdown_view::MarkdownView;
use crate::text_view::TextView;
use crate::theme;

actions!(bromine, [NewFile, OpenFile, CloseTab, Quit, Save]);

/// What a new file can be, with the key that picks it. Each key is the first
/// letter of the name, which is how the strip shows it.
const NEW_FORMATS: [(&str, &str, Format); 4] = [
    ("c", "CSV", Format::Csv),
    ("j", "JSON", Format::Json),
    ("m", "Markdown", Format::Markdown),
    ("t", "Text", Format::Text),
];

/// One open document, whichever viewer it needs.
///
/// The tab strip and the focus handling only ever need a location, a focus
/// handle, and a dirty flag, so they ask the tab for those rather than matching
/// on the variant themselves. [`Workspace::add`] is the only place that has to
/// know how a [`Document`] becomes a view.
#[derive(Clone)]
pub(crate) enum TabView {
    Csv(Entity<CsvGrid>),
    Json(Entity<JsonView>),
    Text(Entity<TextView>),
    Markdown(Entity<MarkdownView>),
}

impl TabView {
    /// The file this tab shows, or its working name.
    fn location<'a>(&self, cx: &'a App) -> &'a Location {
        match self {
            Self::Csv(grid) => grid.read(cx).location(),
            Self::Json(view) => view.read(cx).location(),
            Self::Text(view) => view.read(cx).location(),
            Self::Markdown(view) => view.read(cx).location(),
        }
    }

    /// The handle that makes this tab's view the target of key events.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Csv(grid) => grid.read(cx).focus_handle().clone(),
            Self::Json(view) => view.read(cx).focus_handle().clone(),
            Self::Text(view) => view.read(cx).focus_handle().clone(),
            Self::Markdown(view) => view.read(cx).focus_handle().clone(),
        }
    }

    fn focus(&self, window: &mut Window, cx: &App) {
        match self {
            Self::Csv(grid) => grid.read(cx).focus(window),
            Self::Json(view) => view.read(cx).focus(window),
            Self::Text(view) => view.read(cx).focus(window),
            Self::Markdown(view) => view.read(cx).focus(window),
        }
    }

    /// Whether this tab has edits that are not on disk yet.
    fn is_dirty(&self, cx: &App) -> bool {
        match self {
            Self::Csv(grid) => grid.read(cx).is_dirty(cx),
            Self::Json(view) => view.read(cx).is_dirty(),
            Self::Text(view) => view.read(cx).is_dirty(),
            Self::Markdown(view) => view.read(cx).is_dirty(),
        }
    }

    /// Write this tab back to its file. Read-only views do nothing.
    fn save(&self, cx: &mut App) {
        match self {
            Self::Csv(grid) => grid.update(cx, |grid, cx| grid.save(cx)),
            Self::Json(_) => {}
            Self::Text(view) => view.update(cx, |view, cx| view.save(cx)),
            Self::Markdown(view) => view.update(cx, |view, cx| view.save(cx)),
        }
    }

    /// Write this untitled tab to `path`, which is its file from then on.
    fn save_as(&self, path: PathBuf, cx: &mut App) {
        match self {
            Self::Csv(grid) => grid.update(cx, |grid, cx| grid.save_as(path, cx)),
            Self::Json(_) => {}
            Self::Text(view) => view.update(cx, |view, cx| view.save_as(path, cx)),
            Self::Markdown(view) => view.update(cx, |view, cx| view.save_as(path, cx)),
        }
    }
}

/// The set of open documents and the visible one.
pub struct Workspace {
    tabs: Vec<TabView>,
    /// Index of the visible tab. Meaningless when `tabs` is empty, in which case
    /// it is kept at zero so indexing never needs a special case.
    active: usize,
    /// The last thing that went wrong, cleared by the next successful open.
    error: Option<SharedString>,
    /// True while the open or the save panel is up. macOS hands out a single
    /// shared `NSOpenPanel`, so a second prompt would reconfigure the one on
    /// screen, and two save panels would not say which tab each one is for.
    prompting: bool,
    /// Whether the strip that asks what kind of file to make is showing.
    choosing_format: bool,
    /// The tab the user asked to close while it had unsaved edits. Asking twice
    /// discards them, because there is no undo behind this: one keystroke should
    /// not be able to throw away work it never mentioned.
    pending_close: Option<usize>,
    /// Whether the user has already been warned that quitting would lose
    /// edits. A second Quit goes through; any change in a tab clears this, so
    /// an edit made after the warning makes the next Quit ask again.
    pending_quit: bool,
    /// Focused when no tab is open, so shortcuts still have a target, and while
    /// the new-file strip is up, so its letters do not reach the tab.
    focus_handle: FocusHandle,
}

impl Workspace {
    /// Build an empty workspace.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            error: None,
            prompting: false,
            choosing_format: false,
            pending_close: None,
            pending_quit: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Follow a new tab's notifications, so the tab strip redraws when the view
    /// behind it changes: a title's dirty dot is read during the workspace's own
    /// render, and a child's `cx.notify()` does not redraw its parent.
    fn track<T: 'static>(&mut self, entity: &Entity<T>, cx: &mut Context<Self>) {
        cx.observe(entity, |workspace: &mut Self, _, cx| {
            // The view changed under the user, so any half-given close or quit
            // instruction is stale. In particular, saving a tab must disarm the
            // quit warning that a save was offered for.
            workspace.pending_close = None;
            workspace.pending_quit = false;
            cx.notify();
        })
        .detach();
    }

    /// How many documents are open.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Which tab is visible.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The visible document, if there is one.
    pub(crate) fn active_tab(&self) -> Option<&TabView> {
        self.tabs.get(self.active)
    }

    /// The last open failure, formatted for display.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().map(|error| &**error)
    }

    /// The focus handle of the visible document, if there is one.
    pub fn active_focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        self.tabs.get(self.active).map(|tab| tab.focus_handle(cx))
    }

    /// Give keyboard focus to the visible document, or to the workspace when
    /// nothing is open.
    pub fn focus_active(&self, window: &mut Window, cx: &App) {
        match self.active_tab() {
            Some(tab) => tab.focus(window, cx),
            None => self.focus_handle.focus(window),
        }
    }

    /// Open `path`, or show the tab that already has it.
    ///
    /// Returns whether the document is now open. A file that is already open is
    /// focused rather than opened twice, which is what a browser does and what
    /// stops the tab bar filling with duplicates of the same file.
    pub fn open(&mut self, path: impl Into<PathBuf>, cx: &mut Context<Self>) -> bool {
        let path = path.into();

        if let Some(index) = self.index_of(&path, cx) {
            self.active = index;
            self.error = None;
            cx.notify();
            return true;
        }

        match load_document(&path) {
            Ok(document) => {
                self.add(path.into(), document, cx);
                true
            }
            Err(error) => {
                self.error = Some(SharedString::from(error.to_string()));
                cx.notify();
                false
            }
        }
    }

    /// Show an empty document of `format` in a new tab.
    ///
    /// Nothing is written until the user saves it, which is also when it gets a
    /// real name.
    pub fn create(&mut self, format: Format, cx: &mut Context<Self>) {
        let location = Location::untitled(format, |name| {
            self.tabs.iter().any(|tab| {
                matches!(tab.location(cx), Location::Untitled(taken) if taken.as_str() == name)
            })
        });
        self.add(location, Document::blank(format), cx);
    }

    /// Give `document` the view that draws it, in a new visible tab.
    fn add(&mut self, location: Location, document: Document, cx: &mut Context<Self>) {
        let tab = match document {
            Document::Csv(document) => {
                let grid = cx.new(|cx| CsvGrid::new(location, document, cx));
                self.track(&grid, cx);
                TabView::Csv(grid)
            }
            Document::Json(document) => {
                let view = cx.new(|cx| JsonView::new(location, document, cx));
                self.track(&view, cx);
                TabView::Json(view)
            }
            Document::Text(document) => {
                let view = cx.new(|cx| TextView::new(location, document, cx));
                self.track(&view, cx);
                TabView::Text(view)
            }
            Document::Markdown(document) => {
                let view = cx.new(|cx| MarkdownView::new(location, document, cx));
                self.track(&view, cx);
                TabView::Markdown(view)
            }
        };
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.error = None;
        cx.notify();
    }

    /// Show the tab at `index` and move keyboard focus into it.
    pub fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }

        // Moving away from a tab withdraws a close that was only warned about.
        self.pending_close = None;

        if index != self.active {
            self.active = index;
            cx.notify();
        }
        self.focus_active(window, cx);
    }

    /// Close the tab at `index` and show a neighbour.
    ///
    /// A tab with unsaved edits asks first: the request is recorded and answered
    /// with a notice, and asking again for the same tab drops the edits. Nothing
    /// here can undo a discard, so one keystroke must not be enough.
    pub fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }

        if self.tabs[index].is_dirty(cx) && self.pending_close != Some(index) {
            self.pending_close = Some(index);
            self.error = Some(SharedString::from(
                "this tab has unsaved changes: Cmd+S keeps them, closing it again discards them",
            ));
            cx.notify();
            return;
        }

        // The notice was ours, so it goes with the tab that raised it.
        if self.pending_close.take().is_some() {
            self.error = None;
        }

        self.tabs.remove(index);

        if self.tabs.is_empty() {
            self.active = 0;
        } else if index < self.active {
            // Everything after the closed tab shifted down by one.
            self.active -= 1;
        } else if self.active >= self.tabs.len() {
            // The visible tab was the last one, so clamp to the new end.
            self.active = self.tabs.len() - 1;
        }

        self.focus_active(window, cx);
        cx.notify();
    }

    /// Close the visible tab.
    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.close(self.active, window, cx);
        }
    }

    /// Quit, refusing once when a tab has edits that are not on disk.
    ///
    /// The rule is the one closing a dirty tab already uses: the first request
    /// explains itself in the error strip, and a second one goes through. There
    /// is no undo for a discarded edit, so one keystroke must not be able to
    /// end the process and take the work with it.
    ///
    /// Returns whether quitting was allowed, which is how the tests can tell
    /// the two requests apart on a platform where `App::quit` does nothing.
    pub fn request_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tabs.iter().any(|tab| tab.is_dirty(cx)) && !self.pending_quit {
            self.pending_quit = true;
            self.error = Some(SharedString::from(
                "unsaved changes: Cmd+S keeps them, Cmd+Q again quits without saving",
            ));
            cx.notify();
            return false;
        }

        cx.quit();
        true
    }

    /// Ask the user for files and open the ones they pick.
    ///
    /// The panel gives no way to filter by extension, so a user can pick any
    /// file; [`load_document`] rejects what it cannot show and the reason lands
    /// in the error strip rather than in a dialog.
    fn request_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompting {
            return;
        }
        self.prompting = true;

        // On an unbundled executable started from a terminal the app may not be
        // the active one, and the panel would open behind the window.
        cx.activate(true);

        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from("Open")),
        });

        cx.spawn_in(window, async move |workspace, cx| {
            let picked = prompt.await;

            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.prompting = false;

                // Cancelled, cancelled by the platform, or the channel closed.
                let Ok(Ok(Some(paths))) = picked else {
                    cx.notify();
                    return;
                };

                for path in paths {
                    workspace.open(path, cx);
                }
                workspace.focus_active(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask what kind of file to make, or stop asking.
    ///
    /// The strip takes the keyboard so that one letter answers it.
    fn toggle_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_format {
            self.cancel_new_file(window, cx);
            return;
        }
        self.choosing_format = true;
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn cancel_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing_format = false;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn choose_format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing_format = false;
        self.create(format, cx);
        self.focus_active(window, cx);
    }

    /// The letters and Escape that answer the new-file strip.
    ///
    /// A key a tab did not handle bubbles up to here as well, so nothing is
    /// read unless the workspace itself has the keyboard.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if !self.choosing_format
            || !self.focus_handle.is_focused(window)
            || modifiers.platform
            || modifiers.control
            || modifiers.alt
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.cancel_new_file(window, cx);
        } else if let Some((_, _, format)) = NEW_FORMATS.iter().find(|(letter, ..)| *letter == key)
        {
            self.choose_format(*format, window, cx);
        }
    }

    /// Ask where an untitled tab should live, then write it there.
    ///
    /// The panel does not block the window, so the tab is remembered itself
    /// rather than by its index: tabs can be switched or closed meanwhile.
    fn request_save_as(&mut self, tab: TabView, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompting {
            return;
        }
        self.prompting = true;

        let name = tab.location(cx).title();
        let prompt = cx.prompt_for_new_path(&self.save_directory(cx), Some(&name));

        cx.spawn_in(window, async move |workspace, cx| {
            let picked = prompt.await;

            let _ = workspace.update_in(cx, |workspace, _window, cx| {
                workspace.prompting = false;
                if let Ok(Ok(Some(path))) = picked {
                    workspace.save_as(&tab, path, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where the save panel starts: beside the newest open file, else at home.
    fn save_directory(&self, cx: &App) -> PathBuf {
        self.tabs
            .iter()
            .rev()
            .filter_map(|tab| Some(canonical(tab.location(cx).path()?).parent()?.to_path_buf()))
            // The panel cannot resolve a relative directory, and an empty one
            // is what a bare file name that has since been deleted leaves.
            .find(|directory| directory.is_absolute())
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Write an untitled tab to the path the user picked for it.
    fn save_as(&mut self, tab: &TabView, chosen: PathBuf, cx: &mut Context<Self>) {
        let path = tab.location(cx).complete(chosen.clone());

        // The panel already asked about replacing a file, but only for the name
        // as it was typed.
        let refusal = if path != chosen && path.exists() {
            Some("already exists")
        } else if self.index_of(&path, cx).is_some() {
            Some("is open in another tab")
        } else {
            None
        };

        self.error = refusal
            .map(|reason| SharedString::from(format!("not saved: {} {reason}", path.display())));
        if refusal.is_none() {
            tab.save_as(path, cx);
        }
        cx.notify();
    }

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_new_file(window, cx);
    }

    fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        self.request_open(window, cx);
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(window, cx);
    }

    fn quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        self.request_quit(cx);
    }

    /// Save the visible document.
    ///
    /// This is the one place a tab's unsaved edits become bytes on disk, so the
    /// menu item, Cmd+S, and any future affordance all share it. A tab that has
    /// no file yet is asked for one first.
    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        match tab.location(cx) {
            Location::File(_) => tab.save(cx),
            Location::Untitled(_) => self.request_save_as(tab, window, cx),
        }
    }

    /// The index of an already-open document with the same file behind `path`.
    ///
    /// Both sides are canonicalized, so `fixtures/people.csv` from the command
    /// line and the absolute path a file dialog returns are recognised as one
    /// file rather than two tabs.
    fn index_of(&self, path: &Path, cx: &App) -> Option<usize> {
        let wanted = canonical(path);
        self.tabs
            .iter()
            .position(|tab| tab.location(cx).path().map(canonical).as_ref() == Some(&wanted))
    }

    fn tab_bar(&self, cx: &Context<Self>) -> Div {
        let mut tabs = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            tabs.push(self.tab(index, tab, cx));
        }

        div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .bg(theme::surface())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .children(tabs),
            )
            .child(self.link("new-file", "new", Self::toggle_new_file, cx))
            .child(self.link("open-file", "open", Self::request_open, cx))
    }

    /// A word that does something, in the strips above the document.
    fn link(
        &self,
        id: &'static str,
        label: &'static str,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .px_3()
            .py_2()
            .cursor_pointer()
            .text_xs()
            .text_color(theme::accent())
            .child(label)
            .on_click(cx.listener(move |this, _event, window, cx| action(this, window, cx)))
    }

    /// The strip that asks what kind of file to make.
    ///
    /// The underlined letter is the key that picks it.
    fn new_file_strip(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.choosing_format {
            return None;
        }
        let choices = NEW_FORMATS.map(|(_, name, format)| {
            let (letter, rest) = name.split_at(1);
            div()
                .id(name)
                .debug_selector(move || format!("new-{name}"))
                .flex()
                .flex_row()
                .px_3()
                .py_2()
                .cursor_pointer()
                .text_color(theme::accent())
                .child(div().underline().child(letter))
                .child(rest)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.choose_format(format, window, cx);
                }))
        });

        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .pl_3()
                .text_xs()
                .bg(theme::surface())
                .border_b_1()
                .border_color(theme::border())
                .child(div().text_color(theme::text_muted()).child("new file"))
                .children(choices)
                .child(div().flex_1())
                .child(self.link("cancel-new", "cancel", Self::cancel_new_file, cx)),
        )
    }

    fn tab(&self, index: usize, tab: &TabView, cx: &Context<Self>) -> Div {
        let visible = index == self.active;
        // A dot marks edits that are not on disk yet. JSON is read only, so its
        // title never changes.
        let mut title = tab.location(cx).title();
        if tab.is_dirty(cx) {
            title.push_str(" \u{2022}");
        }

        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w(px(0.0))
            .border_r_1()
            .border_color(theme::border())
            .when(visible, |el| el.bg(theme::background()))
            .child(
                div()
                    .id(ElementId::named_usize("tab", index))
                    .debug_selector({
                        let selector = format!("tab-{index}");
                        move || selector
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .text_color(if visible {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .child(
                        div()
                            .font_family(theme::monospace())
                            .truncate()
                            .child(SharedString::from(title)),
                    )
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.activate(index, window, cx);
                    })),
            )
            .child(
                div()
                    .id(ElementId::named_usize("tab-close", index))
                    .debug_selector({
                        let selector = format!("tab-close-{index}");
                        move || selector
                    })
                    .px_2()
                    .py_2()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("\u{d7}")
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.close(index, window, cx);
                    })),
            )
    }

    fn error_strip(&self, cx: &Context<Self>) -> Div {
        let Some(error) = self.error.clone() else {
            return div();
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .w_full()
            .px_3()
            .py_2()
            .bg(theme::surface())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_xs()
                    .text_color(theme::warning())
                    .child(error),
            )
            .child(
                div()
                    .id("dismiss-error")
                    .px_2()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("dismiss")
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.error = None;
                        cx.notify();
                    })),
            )
    }

    fn empty_state(&self, cx: &Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(div().text_color(theme::text_muted()).child("No file open"))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(format!("Bromine {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(
                self.link("empty-open", "Open a file", Self::request_open, cx)
                    .text_sm(),
            )
            .child(
                self.link("empty-new", "Make a new one", Self::toggle_new_file, cx)
                    .text_sm(),
            )
    }

    fn body(&self, cx: &Context<Self>) -> Div {
        let content: Option<AnyElement> = match self.active_tab() {
            Some(TabView::Csv(grid)) => Some(grid.clone().into_any_element()),
            Some(TabView::Json(view)) => Some(view.clone().into_any_element()),
            Some(TabView::Text(view)) => Some(view.clone().into_any_element()),
            Some(TabView::Markdown(view)) => Some(view.clone().into_any_element()),
            None => None,
        };

        match content {
            Some(content) => div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(content),
            None => self.empty_state(cx),
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Clicking into a tab takes the keyboard with it, and a strip whose
        // letters no longer work is not asking anything.
        self.choosing_format &= self.focus_handle.is_focused(window);

        div()
            .id("workspace")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .text_color(theme::text())
            .text_sm()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::save))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseDownEvent, window, _cx| {
                    // With no document open there is nothing else to hold focus,
                    // and without focus the window-level shortcuts never fire.
                    if this.tabs.is_empty() {
                        this.focus_handle.focus(window);
                    }
                }),
            )
            .child(self.tab_bar(cx))
            .children(self.new_file_strip(cx))
            .child(self.error_strip(cx))
            .child(self.body(cx))
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bromine_core::parse_json;
    use gpui::{KeyBinding, Modifiers, TestAppContext, VisualTestContext};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
    }

    fn tab_count(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> usize {
        cx.update(|_window, app| workspace.read(app).tab_count())
    }

    fn active_index(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> usize {
        cx.update(|_window, app| workspace.read(app).active_index())
    }

    fn query_of(
        cx: &mut VisualTestContext,
        workspace: &Entity<Workspace>,
        index: usize,
    ) -> Option<String> {
        cx.update(|_window, app| match workspace.read(app).tabs.get(index) {
            Some(TabView::Csv(grid)) => Some(grid.read(app).query().to_string()),
            _ => None,
        })
    }

    /// How many lines the JSON tab at `index` draws, or `None` when that tab is
    /// not a JSON view.
    fn json_line_count(
        cx: &mut VisualTestContext,
        workspace: &Entity<Workspace>,
        index: usize,
    ) -> Option<usize> {
        cx.update(|_window, app| match workspace.read(app).tabs.get(index) {
            Some(TabView::Json(view)) => Some(view.read(app).line_count()),
            _ => None,
        })
    }

    fn bind_shortcuts(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) {
        cx.update(|window, app| {
            app.bind_keys([
                KeyBinding::new("cmd-n", NewFile, None),
                KeyBinding::new("cmd-o", OpenFile, None),
                KeyBinding::new("cmd-w", CloseTab, None),
                KeyBinding::new("cmd-s", Save, None),
            ]);
            workspace.read(app).focus_active(window, app);
        });
    }

    #[gpui::test]
    fn opening_a_markdown_file_creates_a_markdown_tab(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        let opened = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open(fixture("notes.md"), cx))
        });

        assert!(opened);
        assert_eq!(tab_count(cx, &workspace), 1);
        assert!(
            cx.update(|_window, app| workspace.read(app).tabs.first().is_some_and(
                |tab| matches!(tab, TabView::Markdown(view) if view.read(app).location().title() == "notes.md")
            )),
            "the Markdown file should open in the Markdown view"
        );
    }

    #[gpui::test]
    fn cmd_s_saves_the_visible_markdown_tab(cx: &mut TestAppContext) {
        let directory =
            std::env::temp_dir().join(format!("bromine-workspace-save-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the temporary directory is created");
        let path = directory.join("notes.md");
        std::fs::write(&path, "# Title\n").expect("the file is written");

        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));
        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open(path.clone(), cx))
        });
        bind_shortcuts(cx, &workspace);
        cx.update(|window, app| window.draw(app).clear());

        cx.simulate_input("X");
        cx.simulate_keystrokes("cmd-s");

        assert_eq!(
            std::fs::read_to_string(&path).expect("the file reads back"),
            "X# Title\n"
        );
        assert!(
            cx.update(|_window, app| workspace
                .read(app)
                .active_tab()
                .is_some_and(|tab| !tab.is_dirty(app))),
            "saving clears the dirty flag"
        );

        std::fs::remove_dir_all(&directory).expect("the temporary directory is removed");
    }

    /// A directory of its own for one test, removed again when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("bromine-new-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&directory).expect("the temporary directory is created");
            Self(directory)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.file(name)).expect("the file reads back")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An empty workspace with the app's shortcuts and the editors' keys.
    fn empty(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));
        cx.update(|_window, app| crate::bind_text_editor_keys(app));
        bind_shortcuts(cx, &workspace);
        draw(cx);
        (workspace, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, app| window.draw(app).clear());
    }

    fn titles(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> Vec<String> {
        cx.update(|_window, app| {
            let tabs = &workspace.read(app).tabs;
            tabs.iter().map(|tab| tab.location(app).title()).collect()
        })
    }

    fn error_of(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> Option<String> {
        cx.update(|_window, app| workspace.read(app).error().map(str::to_string))
    }

    fn is_dirty(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> bool {
        cx.update(|_window, app| {
            let tab = workspace.read(app).active_tab().expect("a tab is open");
            tab.is_dirty(app)
        })
    }

    /// Answer the save panel that is up with `path`, or cancel it.
    fn answer_panel(cx: &mut VisualTestContext, path: Option<PathBuf>) {
        cx.simulate_new_path_selection(|_directory| path);
        cx.run_until_parked();
        draw(cx);
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let at = cx.debug_bounds(selector).expect("it was laid out").center();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        draw(cx);
    }

    #[gpui::test]
    fn cmd_n_and_a_letter_make_each_kind_of_file(cx: &mut TestAppContext) {
        let (workspace, cx) = empty(cx);

        for keys in ["cmd-n c", "cmd-n j", "cmd-n m", "cmd-n t", "cmd-n c"] {
            cx.simulate_keystrokes(keys);
            draw(cx);
        }

        assert_eq!(
            titles(cx, &workspace),
            [
                "Untitled.csv",
                "Untitled.json",
                "Untitled.md",
                "Untitled.txt",
                "Untitled 2.csv"
            ]
        );
        assert_eq!(active_index(cx, &workspace), 4, "the newest one is shown");
        assert!(!is_dirty(cx, &workspace), "nothing is lost by closing it");
    }

    #[gpui::test]
    fn the_new_button_makes_a_file_with_the_pointer(cx: &mut TestAppContext) {
        let (workspace, cx) = empty(cx);

        click(cx, "new-file");
        click(cx, "new-Markdown");
        assert_eq!(titles(cx, &workspace), ["Untitled.md"]);

        // The new tab has the keyboard without another click.
        cx.simulate_input("# Hi");
        assert!(is_dirty(cx, &workspace));
    }

    #[gpui::test]
    fn a_new_markdown_file_shows_where_typing_will_go(cx: &mut TestAppContext) {
        let (workspace, cx) = empty(cx);
        cx.simulate_keystrokes("cmd-n m");
        draw(cx);
        assert!(
            cx.debug_bounds("md-row-0").is_some(),
            "the empty line is drawn, which is what carries the caret"
        );
        assert!(!is_dirty(cx, &workspace));
    }

    #[gpui::test]
    fn the_new_file_strip_gives_the_keyboard_back(cx: &mut TestAppContext) {
        let (workspace, cx) = empty(cx);
        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx)
            });
        });
        let choosing = |cx: &mut VisualTestContext| {
            cx.update(|_window, app| workspace.read(app).choosing_format)
        };

        for close in ["escape", "cmd-n"] {
            cx.simulate_keystrokes("cmd-n");
            draw(cx);
            assert!(choosing(cx));
            cx.simulate_keystrokes(close);
            draw(cx);
            assert!(!choosing(cx), "{close} closes the strip");
        }

        // Clicking into the document is another way to change one's mind.
        cx.simulate_keystrokes("cmd-n");
        draw(cx);
        click(cx, "row-0");
        assert!(!choosing(cx));

        cx.simulate_keystrokes("c");
        assert_eq!(tab_count(cx, &workspace), 1);
        assert_eq!(query_of(cx, &workspace, 0).as_deref(), Some("c"));
    }

    #[gpui::test]
    fn saving_an_untitled_table_asks_for_a_name_once(cx: &mut TestAppContext) {
        let scratch = Scratch::new("table");
        let (workspace, cx) = empty(cx);
        cx.simulate_keystrokes("cmd-n c");
        draw(cx);

        // The only cell of a new table is marked, so a paste lands in it.
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("ada\t10\ngrace\t9".into()));
        cx.simulate_keystrokes("cmd-v");
        draw(cx);
        assert!(is_dirty(cx, &workspace));

        cx.simulate_keystrokes("cmd-s");
        answer_panel(cx, Some(scratch.file("scores.csv")));
        assert_eq!(
            scratch.read("scores.csv"),
            "column 1,column 2\nada,10\ngrace,9\n"
        );
        assert_eq!(titles(cx, &workspace), ["scores.csv"]);
        assert!(!is_dirty(cx, &workspace));

        cx.simulate_keystrokes("cmd-z cmd-s");
        assert!(!cx.did_prompt_for_new_path(), "it has a file now");
        assert_eq!(scratch.read("scores.csv"), "column 1\n\"\"\n");
    }

    #[gpui::test]
    fn saving_untitled_text_keeps_the_editor_and_completes_the_name(cx: &mut TestAppContext) {
        let scratch = Scratch::new("text");
        let (workspace, cx) = empty(cx);

        for (keys, typed, chosen, written) in [
            ("cmd-n t", "hello", "notes", "notes.txt"),
            ("cmd-n m", "# Hi", "readme", "readme.md"),
            ("cmd-n j", "[1]", "list", "list.json"),
        ] {
            cx.simulate_keystrokes(keys);
            draw(cx);
            cx.simulate_input(typed);
            cx.simulate_keystrokes("cmd-s");
            answer_panel(cx, Some(scratch.file(chosen)));

            assert_eq!(scratch.read(written), typed);
            assert!(!is_dirty(cx, &workspace));

            // Still the same editor, now writing to the same file.
            cx.simulate_input("!");
            cx.simulate_keystrokes("cmd-s");
            assert_ne!(scratch.read(written), typed);
        }
        assert_eq!(
            titles(cx, &workspace),
            ["notes.txt", "readme.md", "list.json"]
        );
    }

    #[gpui::test]
    fn cancelling_the_save_panel_leaves_the_tab_as_it_was(cx: &mut TestAppContext) {
        let (workspace, cx) = empty(cx);
        cx.simulate_keystrokes("cmd-n t");
        draw(cx);
        cx.simulate_input("draft");

        cx.simulate_keystrokes("cmd-s cmd-s");
        answer_panel(cx, None);
        assert!(!cx.did_prompt_for_new_path(), "one panel at a time");

        assert_eq!(titles(cx, &workspace), ["Untitled.txt"]);
        assert!(is_dirty(cx, &workspace));
        assert_eq!(error_of(cx, &workspace), None);

        cx.simulate_keystrokes("cmd-s");
        assert!(cx.did_prompt_for_new_path(), "and it can be asked again");
    }

    #[gpui::test]
    fn a_save_that_cannot_be_written_stays_untitled(cx: &mut TestAppContext) {
        let scratch = Scratch::new("refused");
        let (workspace, cx) = empty(cx);
        for (index, keys) in ["cmd-n c", "cmd-n m", "cmd-n t"].into_iter().enumerate() {
            cx.simulate_keystrokes(keys);
            draw(cx);
            cx.simulate_keystrokes("cmd-s");
            answer_panel(cx, Some(scratch.file("absent").join("new.txt")));
            assert!(titles(cx, &workspace)[index].starts_with("Untitled"));
        }
    }

    #[gpui::test]
    fn saving_never_replaces_a_file_the_panel_did_not_ask_about(cx: &mut TestAppContext) {
        let scratch = Scratch::new("replace");
        std::fs::write(scratch.file("notes.txt"), "keep me").expect("the file is written");
        let (workspace, cx) = empty(cx);
        cx.simulate_keystrokes("cmd-n t");
        draw(cx);
        cx.simulate_input("new");

        cx.simulate_keystrokes("cmd-s");
        answer_panel(cx, Some(scratch.file("notes")));
        assert_eq!(scratch.read("notes.txt"), "keep me");
        let error = error_of(cx, &workspace).expect("the refusal is explained");
        assert!(error.contains("already exists"), "unexpected: {error}");

        // Picking the file by its whole name is what the panel does ask about.
        cx.simulate_keystrokes("cmd-s");
        answer_panel(cx, Some(scratch.file("notes.txt")));
        assert_eq!(scratch.read("notes.txt"), "new");
        assert_eq!(error_of(cx, &workspace), None);
    }

    #[gpui::test]
    fn saving_over_a_file_that_is_open_in_another_tab_is_refused(cx: &mut TestAppContext) {
        let scratch = Scratch::new("open-elsewhere");
        let path = scratch.file("notes.txt");
        std::fs::write(&path, "keep me").expect("the file is written");
        let (workspace, cx) = empty(cx);
        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open(path.clone(), cx));
        });

        cx.simulate_keystrokes("cmd-n t");
        draw(cx);
        cx.simulate_keystrokes("cmd-s");
        // The panel starts beside the file that is already open.
        let expected = canonical(&scratch.0);
        cx.simulate_new_path_selection(|directory| {
            assert_eq!(directory, expected);
            Some(path)
        });
        cx.run_until_parked();

        assert_eq!(scratch.read("notes.txt"), "keep me");
        let error = error_of(cx, &workspace).expect("the refusal is explained");
        assert!(error.contains("another tab"), "unexpected: {error}");
        assert_eq!(titles(cx, &workspace), ["notes.txt", "Untitled.txt"]);
    }

    #[gpui::test]
    fn the_save_panel_writes_the_tab_it_was_opened_for(cx: &mut TestAppContext) {
        let scratch = Scratch::new("switched");
        let (workspace, cx) = empty(cx);
        cx.simulate_keystrokes("cmd-n t");
        draw(cx);
        cx.simulate_input("first");
        cx.simulate_keystrokes("cmd-s cmd-n t");
        draw(cx);
        cx.simulate_input("second");

        answer_panel(cx, Some(scratch.file("first.txt")));
        assert_eq!(scratch.read("first.txt"), "first");
        assert_eq!(titles(cx, &workspace), ["first.txt", "Untitled 2.txt"]);
        assert!(is_dirty(cx, &workspace), "the visible tab was not saved");
    }

    #[gpui::test]
    fn opening_two_files_creates_two_tabs_and_shows_the_newest(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        let opened = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                (
                    workspace.open(fixture("people.csv"), cx),
                    workspace.open(fixture("quirky.csv"), cx),
                )
            })
        });

        assert_eq!(opened, (true, true));
        assert_eq!(tab_count(cx, &workspace), 2);
        assert_eq!(active_index(cx, &workspace), 1);
    }

    #[gpui::test]
    fn opening_the_same_file_twice_focuses_the_tab_it_already_has(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.open(fixture("quirky.csv"), cx);
                // Relative and absolute forms of one file must not become two tabs.
                workspace.open(fixture("people.csv"), cx);
            })
        });

        assert_eq!(tab_count(cx, &workspace), 2);
        assert_eq!(active_index(cx, &workspace), 0);
    }

    #[gpui::test]
    fn clicking_a_tab_makes_it_the_visible_one(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.open(fixture("quirky.csv"), cx);
            })
        });
        assert_eq!(active_index(cx, &workspace), 1);

        let tab = cx
            .debug_bounds("tab-0")
            .expect("the first tab was laid out");
        cx.simulate_mouse_down(tab.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(tab.center(), MouseButton::Left, Modifiers::none());

        assert_eq!(active_index(cx, &workspace), 0);
    }

    #[gpui::test]
    fn the_close_button_removes_a_tab_without_closing_the_others(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.open(fixture("quirky.csv"), cx);
            })
        });

        let close = cx
            .debug_bounds("tab-close-0")
            .expect("the first tab's close button was laid out");
        cx.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(close.center(), MouseButton::Left, Modifiers::none());

        assert_eq!(tab_count(cx, &workspace), 1);
        // The closed tab was before the visible one, so the visible tab shifted down.
        assert_eq!(active_index(cx, &workspace), 0);
    }

    #[gpui::test]
    fn closing_the_last_tab_leaves_an_empty_workspace(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx)
            });
        });

        cx.update(|window, app| {
            workspace.update(app, |workspace, cx| workspace.close_active(window, cx));
        });

        assert_eq!(tab_count(cx, &workspace), 0);
        assert!(
            cx.update(|_window, app| workspace.read(app).active_tab().is_none()),
            "no tab should be visible once the last one closes"
        );
    }

    #[gpui::test]
    fn closing_a_tab_with_unsaved_edits_asks_before_it_discards_them(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx)
            });
        });

        // Give the grid an edit the way a user does: click its add-row button.
        let button = cx
            .debug_bounds("edit-insert-row")
            .expect("the grid's add-row button was laid out");
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());

        assert!(
            cx.update(|_window, app| workspace
                .read(app)
                .active_tab()
                .is_some_and(|tab| tab.is_dirty(app))),
            "the click should have left the tab dirty"
        );

        cx.update(|window, app| {
            workspace.update(app, |workspace, cx| workspace.close(0, window, cx))
        });
        assert_eq!(
            tab_count(cx, &workspace),
            1,
            "one close must not discard edits"
        );
        assert!(
            cx.update(|_window, app| workspace.read(app).error().is_some()),
            "the refusal has to say what happened"
        );

        cx.update(|window, app| {
            workspace.update(app, |workspace, cx| workspace.close(0, window, cx))
        });
        assert_eq!(tab_count(cx, &workspace), 0, "asking twice discards them");
        assert!(
            cx.update(|_window, app| workspace.read(app).error().is_none()),
            "the notice belonged to the tab that has now gone"
        );
    }

    #[gpui::test]
    fn quitting_with_clean_tabs_does_not_ask(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        let allowed = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.request_quit(cx)
            })
        });

        assert!(allowed, "a workspace with no unsaved edits quits at once");
    }

    #[gpui::test]
    fn quitting_with_unsaved_edits_asks_before_it_discards_them(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx)
            });
        });

        // Make the visible tab dirty the way a user does.
        let button = cx
            .debug_bounds("edit-insert-row")
            .expect("the grid's add-row button was laid out");
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());

        let first = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.request_quit(cx))
        });
        assert!(!first, "one Quit must not discard edits");
        let error = cx
            .update(|_window, app| workspace.read(app).error().map(str::to_string))
            .expect("the refusal has to say what happened");
        assert!(
            error.contains("unsaved changes"),
            "unexpected message: {error}"
        );

        // A change in a tab withdraws the warning, so an edit made after it
        // makes the next Quit ask again rather than quitting silently.
        let button = cx
            .debug_bounds("edit-insert-row")
            .expect("the button is still laid out");
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());

        let after_edit = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.request_quit(cx))
        });
        assert!(
            !after_edit,
            "an edit after the warning must re-arm the warning"
        );

        let second = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.request_quit(cx))
        });
        assert!(second, "asking twice quits without saving");
    }

    #[gpui::test]
    fn cmd_w_closes_the_visible_tab_through_the_keymap(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.open(fixture("quirky.csv"), cx);
            })
        });
        bind_shortcuts(cx, &workspace);

        assert_eq!(tab_count(cx, &workspace), 2);
        cx.simulate_keystrokes("cmd-w");
        assert_eq!(tab_count(cx, &workspace), 1);
        cx.simulate_keystrokes("cmd-w");
        assert_eq!(tab_count(cx, &workspace), 0);
    }

    #[gpui::test]
    fn typing_reaches_only_the_visible_tab(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open(fixture("people.csv"), cx);
                workspace.open(fixture("quirky.csv"), cx);
            })
        });
        bind_shortcuts(cx, &workspace);

        cx.simulate_input("ad");
        assert_eq!(
            query_of(cx, &workspace, 1).as_deref(),
            Some("ad"),
            "the visible tab should have received the keystrokes"
        );
        assert_eq!(query_of(cx, &workspace, 0).as_deref(), Some(""));

        // Switch back and type again: the first tab keeps its own search text.
        let tab = cx
            .debug_bounds("tab-0")
            .expect("the first tab was laid out");
        cx.simulate_mouse_down(tab.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(tab.center(), MouseButton::Left, Modifiers::none());

        cx.simulate_input("gr");
        assert_eq!(query_of(cx, &workspace, 0).as_deref(), Some("gr"));
        assert_eq!(query_of(cx, &workspace, 1).as_deref(), Some("ad"));
    }

    #[gpui::test]
    fn a_file_that_cannot_be_opened_reports_why_and_adds_no_tab(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        let opened = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open("notes.yaml", cx))
        });

        assert!(!opened);
        assert_eq!(tab_count(cx, &workspace), 0);
        let error = cx
            .update(|_window, app| workspace.read(app).error().map(str::to_string))
            .expect("an open failure must be reported");
        assert!(
            error.contains("is not a format Bromine can open"),
            "unexpected message: {error}"
        );
    }

    #[gpui::test]
    fn a_later_successful_open_clears_the_previous_error(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));

        cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| {
                workspace.open("notes.yaml", cx);
                workspace.open(fixture("people.csv"), cx);
            })
        });

        assert_eq!(tab_count(cx, &workspace), 1);
        assert_eq!(
            cx.update(|_window, app| workspace.read(app).error().map(str::to_string)),
            None
        );
    }

    /// Write `source` to a temporary `.json` file and return the path.
    ///
    /// `fixtures/` is the contract between the engines, the views, and QA, so a
    /// JSON document a test invents lives in the temporary directory instead.
    fn temporary_json(name: &str, source: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("bromine-workspace-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the temporary directory is created");
        let path = directory.join(format!("{name}.json"));
        std::fs::write(&path, source).expect("the JSON file is written");
        path
    }

    #[gpui::test]
    fn opening_a_json_file_creates_one_json_tab_showing_the_pretty_lines(cx: &mut TestAppContext) {
        let source = r#"{"name": "ada", "roles": ["admin", "author"]}"#;
        let path = temporary_json("json-tab", source);
        // The same parser the workspace will use, so the expectation cannot
        // drift from what the view draws.
        let expected = parse_json(&path, source.to_string())
            .expect("the inline JSON parses")
            .line_count();

        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));
        let opened = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open(path.clone(), cx))
        });

        std::fs::remove_dir_all(path.parent().expect("the path has a directory"))
            .expect("the temporary directory is removed");

        assert!(opened);
        assert_eq!(tab_count(cx, &workspace), 1);
        assert_eq!(
            json_line_count(cx, &workspace, 0),
            Some(expected),
            "the tab should be a JSON view drawing the formatted document"
        );
        // The CSV search box belongs to the grid, so a JSON tab has no query.
        assert_eq!(query_of(cx, &workspace, 0), None);
    }

    #[gpui::test]
    fn a_malformed_json_file_reports_where_it_broke_and_adds_no_tab(cx: &mut TestAppContext) {
        let source = "{\"name\": }";
        let path = temporary_json("malformed-json", source);
        let expected = parse_json(&path, source.to_string())
            .expect_err("the source is malformed")
            .to_string();

        let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(cx));
        let opened = cx.update(|_window, app| {
            workspace.update(app, |workspace, cx| workspace.open(path.clone(), cx))
        });
        let error = cx
            .update(|_window, app| workspace.read(app).error().map(str::to_string))
            .expect("a parse failure must be reported");

        std::fs::remove_dir_all(path.parent().expect("the path has a directory"))
            .expect("the temporary directory is removed");

        assert!(!opened);
        assert_eq!(tab_count(cx, &workspace), 0);
        assert_eq!(error, expected);
        // `CoreError::Json` prints `path:line:column`, which is the position a
        // reader needs to jump to the offending byte.
        assert!(
            error.contains(&format!("{}:1:", path.display())),
            "the reason should carry the broken position: {error}"
        );
    }
}
