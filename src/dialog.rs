//! The [`FileDialog`] builder and the cursive view it assembles.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cursive::Cursive;
use cursive::Vec2;
use cursive::traits::*;
use cursive::view::{View, ViewWrapper};
use cursive::views::{Checkbox, Dialog, DummyView, EditView, LinearLayout, SelectView, TextView};

use crate::fs::{self, Entry};
use crate::{IoMode, ObjectType};

/// Fraction of the space offered by the terminal the dialog aims to occupy.
const WIDTH_RATIO: f32 = 0.6;
const HEIGHT_RATIO: f32 = 0.7;
/// The dialog content never shrinks below this size, so it stays usable on
/// small terminals.
const MIN_SIZE: (usize, usize) = (48, 14);
/// ...nor grows beyond this, so fields stay readable on very large terminals.
const MAX_SIZE: (usize, usize) = (110, 40);

/// Hands out a unique id per dialog so several can coexist without name clashes.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

// Cursive callbacks must be `Send + Sync`, so the shared state and the
// user-supplied callbacks are stored behind `Arc` rather than `Rc`.
type SubmitCb = Arc<dyn Fn(&mut Cursive, &Path) + Send + Sync>;
type CancelCb = Arc<dyn Fn(&mut Cursive) + Send + Sync>;

/// A builder for a filesystem browsing dialog.
///
/// Configure the dialog with the chaining methods, then call [`build`](Self::build)
/// to obtain a view and add it as a layer:
///
/// ```no_run
/// # use cursive_fs::FileDialog;
/// # let mut siv = cursive::default();
/// siv.add_layer(FileDialog::new().on_submit(|_s, _p| {}).build());
/// ```
pub struct FileDialog {
    initial_dir: Option<PathBuf>,
    object_type: ObjectType,
    io_mode: IoMode,
    title: Option<String>,
    show_hidden: bool,
    extensions: Option<Vec<String>>,
    on_submit: Option<SubmitCb>,
    on_cancel: Option<CancelCb>,
}

impl Default for FileDialog {
    fn default() -> Self {
        FileDialog {
            initial_dir: None,
            object_type: ObjectType::File,
            io_mode: IoMode::Read,
            title: None,
            show_hidden: false,
            extensions: None,
            on_submit: None,
            on_cancel: None,
        }
    }
}

impl FileDialog {
    /// Start a new dialog: picks a file, in read mode, browsing the current
    /// working directory.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the directory the browser opens in. If it does not exist the dialog
    /// falls back to the current working directory.
    pub fn initial_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.initial_dir = Some(path.into());
        self
    }

    /// Choose whether the user selects a file or a directory. Default: file.
    pub fn object_type(mut self, object_type: ObjectType) -> Self {
        self.object_type = object_type;
        self
    }

    /// Choose whether the target must exist or may be newly created.
    /// Default: read.
    pub fn io_mode(mut self, io_mode: IoMode) -> Self {
        self.io_mode = io_mode;
        self
    }

    /// Override the dialog title. A sensible default is derived from the
    /// object type and IO mode when this is not set.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Show hidden entries (dotfiles, and hidden-attributed files on Windows)
    /// from the start. The user can still toggle this in the dialog.
    pub fn show_hidden(mut self, show_hidden: bool) -> Self {
        self.show_hidden = show_hidden;
        self
    }

    /// Restrict the file listing to the given extensions (without the leading
    /// dot, case-insensitive). Directories are always shown. Has no effect
    /// when picking a directory.
    pub fn extension_filter(mut self, extensions: &[&str]) -> Self {
        self.extensions = Some(extensions.iter().map(|e| e.to_lowercase()).collect());
        self
    }

    /// Set the callback invoked with the chosen path once the user confirms.
    /// The dialog layer is removed before the callback runs.
    pub fn on_submit<F>(mut self, callback: F) -> Self
    where
        F: Fn(&mut Cursive, &Path) + Send + Sync + 'static,
    {
        self.on_submit = Some(Arc::new(callback));
        self
    }

    /// Set the callback invoked when the user cancels the dialog.
    /// The dialog layer is removed before the callback runs.
    pub fn on_cancel<F>(mut self, callback: F) -> Self
    where
        F: Fn(&mut Cursive) + Send + Sync + 'static,
    {
        self.on_cancel = Some(Arc::new(callback));
        self
    }

    /// Assemble the dialog into a cursive view, ready to be added as a layer.
    pub fn build(self) -> Dialog {
        let FileDialog {
            initial_dir,
            object_type,
            io_mode,
            title,
            show_hidden,
            extensions,
            on_submit,
            on_cancel,
        } = self;

        let start = resolve_start_dir(initial_dir);
        let title = title.unwrap_or_else(|| default_title(object_type, io_mode));
        let names = Names::new(NEXT_ID.fetch_add(1, Ordering::Relaxed));

        let state: Shared = Arc::new(Mutex::new(DialogState {
            current: Some(start.clone()),
            object_type,
            io_mode,
            show_hidden,
            extensions,
            on_submit,
            on_cancel,
        }));

        // The scrollable directory listing.
        let mut select = {
            let st_submit = state.clone();
            let nm_submit = names.clone();
            let st_select = state.clone();
            let nm_select = names.clone();
            SelectView::<Entry>::new()
                .on_submit(move |siv, entry: &Entry| {
                    on_entry_submit(siv, &st_submit, &nm_submit, entry);
                })
                .on_select(move |siv, entry: &Entry| {
                    on_entry_select(siv, &st_select, &nm_select, entry);
                })
        };
        populate(&mut select, &lock(&state));

        // The editable "Location" field at the top.
        let path_edit = {
            let st = state.clone();
            let nm = names.clone();
            EditView::new()
                .content(start.display().to_string())
                .on_submit(move |siv, text| navigate_to_typed(siv, &st, &nm, text))
        };

        // The "Name" field for the selected / new object.
        let name_edit = {
            let st = state.clone();
            let nm = names.clone();
            EditView::new().on_submit(move |siv, _text| try_submit(siv, &st, &nm))
        };

        // The "show hidden files" toggle.
        let hidden_toggle = {
            let st = state.clone();
            let nm = names.clone();
            let mut checkbox = Checkbox::new().on_change(move |siv, checked| {
                lock(&st).show_hidden = checked;
                refresh(siv, &st, &nm);
            });
            let _ = checkbox.set_checked(show_hidden);
            checkbox
        };

        // The directory listing is the greedy child: it soaks up whatever
        // vertical space is left once the fixed-height rows are placed. Every
        // field stretches to the dialog's current width.
        let layout = LinearLayout::vertical()
            .child(TextView::new("Location:"))
            .child(path_edit.with_name(names.path.clone()).full_width())
            .child(DummyView)
            .child(
                select
                    .with_name(names.list.clone())
                    .scrollable()
                    .full_screen(),
            )
            .child(DummyView)
            .child(
                LinearLayout::horizontal()
                    .child(TextView::new("Name: "))
                    .child(name_edit.with_name(names.name.clone()).full_width()),
            )
            .child(
                LinearLayout::horizontal()
                    .child(hidden_toggle)
                    .child(TextView::new(" Show hidden files")),
            );

        // Size the whole dialog as a fraction of the terminal, re-evaluated on
        // every (re)layout so it tracks terminal resizes.
        let content = Proportional::new(layout, WIDTH_RATIO, HEIGHT_RATIO);
        let mut dialog = Dialog::around(content).title(title);

        // "New Folder" is only meaningful when the user may create things.
        if io_mode == IoMode::Write {
            let st = state.clone();
            let nm = names.clone();
            dialog.add_button("New Folder", move |siv| prompt_new_folder(siv, &st, &nm));
        }

        {
            let st = state.clone();
            let nm = names.clone();
            dialog.add_button(submit_label(object_type, io_mode), move |siv| {
                try_submit(siv, &st, &nm)
            });
        }

        {
            let st = state.clone();
            dialog.add_button("Cancel", move |siv| {
                let callback = lock(&st).on_cancel.clone();
                siv.pop_layer();
                if let Some(callback) = callback {
                    callback(siv);
                }
            });
        }

        dialog
    }
}

/// Shared, mutable state threaded through every callback of one dialog.
type Shared = Arc<Mutex<DialogState>>;

struct DialogState {
    /// Directory currently being browsed, or `None` for the drive list.
    current: Option<PathBuf>,
    object_type: ObjectType,
    io_mode: IoMode,
    show_hidden: bool,
    extensions: Option<Vec<String>>,
    on_submit: Option<SubmitCb>,
    on_cancel: Option<CancelCb>,
}

/// Lock the shared state. The dialog is driven from cursive's single UI
/// thread, so the mutex is never actually contended.
fn lock(state: &Shared) -> std::sync::MutexGuard<'_, DialogState> {
    state.lock().expect("file dialog state mutex poisoned")
}

/// Unique view names for one dialog instance, so `call_on_name` is unambiguous
/// even when several file dialogs are stacked.
#[derive(Clone)]
struct Names {
    list: String,
    path: String,
    name: String,
    new_folder: String,
}

impl Names {
    fn new(id: u64) -> Self {
        Names {
            list: format!("cursive_fs_list_{id}"),
            path: format!("cursive_fs_path_{id}"),
            name: format!("cursive_fs_name_{id}"),
            new_folder: format!("cursive_fs_new_folder_{id}"),
        }
    }
}

/// Fill `select` with the listing of the state's current directory.
fn populate(select: &mut SelectView<Entry>, state: &DialogState) {
    select.clear();
    let listing = fs::list_dir(
        state.current.as_deref(),
        state.show_hidden,
        state.extensions.as_deref(),
        state.object_type,
    );
    if let Ok(entries) = listing {
        for entry in entries {
            let label = entry.label();
            select.add_item(label, entry);
        }
    }
}

/// Re-read the current directory and refresh the listing and location field.
fn refresh(siv: &mut Cursive, state: &Shared, names: &Names) {
    let (current, show_hidden, extensions, object_type) = {
        let st = lock(state);
        (
            st.current.clone(),
            st.show_hidden,
            st.extensions.clone(),
            st.object_type,
        )
    };

    match fs::list_dir(
        current.as_deref(),
        show_hidden,
        extensions.as_deref(),
        object_type,
    ) {
        Ok(entries) => {
            siv.call_on_name(&names.list, |sv: &mut SelectView<Entry>| {
                sv.clear();
                for entry in entries {
                    let label = entry.label();
                    sv.add_item(label, entry);
                }
            });
            let path_str = current
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            siv.call_on_name(&names.path, |ev: &mut EditView| {
                let _ = ev.set_content(path_str.as_str());
            });
        }
        Err(err) => show_error(siv, &format!("Cannot open this location: {err}")),
    }
}

/// React to the user activating (Enter / double-click) a listing row.
fn on_entry_submit(siv: &mut Cursive, state: &Shared, names: &Names, entry: &Entry) {
    match entry {
        Entry::Parent(target) => {
            lock(state).current = target.clone();
            refresh(siv, state, names);
        }
        Entry::Dir(path) => {
            lock(state).current = Some(path.clone());
            refresh(siv, state, names);
        }
        Entry::File(path) => {
            set_name_field(siv, names, path);
            // Activating a file is a confirmation, as in GTK / QT pickers.
            try_submit(siv, state, names);
        }
    }
}

/// React to the highlighted row changing: mirror a matching pick into the
/// name field so the action button targets it.
fn on_entry_select(siv: &mut Cursive, state: &Shared, names: &Names, entry: &Entry) {
    let object_type = lock(state).object_type;
    let path = match (entry, object_type) {
        (Entry::File(p), ObjectType::File) => Some(p),
        (Entry::Dir(p), ObjectType::Directory) => Some(p),
        _ => None,
    };
    if let Some(path) = path {
        set_name_field(siv, names, path);
    }
}

/// Put `path`'s file name into the dialog's name field.
fn set_name_field(siv: &mut Cursive, names: &Names, path: &Path) {
    if let Some(file_name) = path.file_name() {
        let file_name = file_name.to_string_lossy().into_owned();
        siv.call_on_name(&names.name, |ev: &mut EditView| {
            let _ = ev.set_content(file_name.as_str());
        });
    }
}

/// Navigate to a directory the user typed into the location field.
fn navigate_to_typed(siv: &mut Cursive, state: &Shared, names: &Names, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let path = PathBuf::from(text);
    if path.is_dir() {
        let path = path.canonicalize().unwrap_or(path);
        lock(state).current = Some(path);
        refresh(siv, state, names);
    } else {
        show_error(siv, "That location is not an existing directory.");
    }
}

/// Validate the current selection and, if it is acceptable, finish the dialog.
fn try_submit(siv: &mut Cursive, state: &Shared, names: &Names) {
    let name = siv
        .call_on_name(&names.name, |ev: &mut EditView| ev.get_content())
        .map(|content| content.trim().to_string())
        .unwrap_or_default();

    let (current, object_type, io_mode, callback) = {
        let st = lock(state);
        (
            st.current.clone(),
            st.object_type,
            st.io_mode,
            st.on_submit.clone(),
        )
    };

    let Some(current) = current else {
        show_error(siv, "Please choose a drive or directory first.");
        return;
    };

    // Resolve the name field against the browsed directory.
    let target = if name.is_empty() {
        current
    } else {
        let typed = Path::new(&name);
        if typed.is_absolute() {
            typed.to_path_buf()
        } else {
            current.join(&name)
        }
    };

    match object_type {
        ObjectType::File => {
            if name.is_empty() {
                show_error(siv, "Please enter a file name.");
                return;
            }
            match io_mode {
                IoMode::Read => {
                    if target.is_file() {
                        finish(siv, callback, &target);
                    } else {
                        show_error(siv, "The selected file does not exist.");
                    }
                }
                IoMode::Write => {
                    if target.is_dir() {
                        show_error(siv, "A directory with that name already exists.");
                    } else if target.exists() {
                        confirm_overwrite(siv, callback, target);
                    } else if target.parent().map(Path::is_dir).unwrap_or(false) {
                        finish(siv, callback, &target);
                    } else {
                        show_error(siv, "The destination folder does not exist.");
                    }
                }
            }
        }
        ObjectType::Directory => match io_mode {
            IoMode::Read => {
                if target.is_dir() {
                    finish(siv, callback, &target);
                } else {
                    show_error(siv, "The selected directory does not exist.");
                }
            }
            IoMode::Write => {
                if target.is_file() {
                    show_error(siv, "A file with that name already exists.");
                } else if target.is_dir() {
                    finish(siv, callback, &target);
                } else {
                    match std::fs::create_dir_all(&target) {
                        Ok(()) => finish(siv, callback, &target),
                        Err(err) => {
                            show_error(siv, &format!("Cannot create directory: {err}"))
                        }
                    }
                }
            }
        },
    }
}

/// Close the dialog and deliver `path` to the submit callback.
fn finish(siv: &mut Cursive, callback: Option<SubmitCb>, path: &Path) {
    siv.pop_layer();
    if let Some(callback) = callback {
        let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        callback(siv, &resolved);
    }
}

/// Ask the user to confirm overwriting an existing file before finishing.
fn confirm_overwrite(siv: &mut Cursive, callback: Option<SubmitCb>, target: PathBuf) {
    let dialog = Dialog::text(format!(
        "\"{}\" already exists.\nOverwrite it?",
        target.display()
    ))
    .title("Confirm Overwrite")
    .button("Overwrite", move |siv| {
        siv.pop_layer(); // dismiss this confirmation
        finish(siv, callback.clone(), &target);
    })
    .button("Cancel", |siv| {
        siv.pop_layer();
    });
    siv.add_layer(dialog);
}

/// Prompt for a name and create a new directory at the browsed location.
fn prompt_new_folder(siv: &mut Cursive, state: &Shared, names: &Names) {
    let edit_name = names.new_folder.clone();

    let on_create = {
        let state = state.clone();
        let names = names.clone();
        move |siv: &mut Cursive, text: &str| create_folder(siv, &state, &names, text)
    };
    let on_button = {
        let state = state.clone();
        let names = names.clone();
        let edit_name = edit_name.clone();
        move |siv: &mut Cursive| {
            let text = siv
                .call_on_name(&edit_name, |ev: &mut EditView| ev.get_content())
                .map(|content| content.to_string())
                .unwrap_or_default();
            create_folder(siv, &state, &names, &text);
        }
    };

    let dialog = Dialog::around(
        EditView::new()
            .on_submit(on_create)
            .with_name(edit_name)
            .fixed_width(40),
    )
    .title("New Folder")
    .button("Create", on_button)
    .button("Cancel", |siv| {
        siv.pop_layer();
    });
    siv.add_layer(dialog);
}

/// Create the folder named by `name` and refresh the listing on success.
fn create_folder(siv: &mut Cursive, state: &Shared, names: &Names, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        show_error(siv, "Folder name cannot be empty.");
        return;
    }
    let parent = match lock(state).current.clone() {
        Some(parent) => parent,
        None => {
            show_error(siv, "Cannot create a folder here.");
            return;
        }
    };
    match fs::create_dir(&parent, name) {
        Ok(_) => {
            siv.pop_layer(); // dismiss the new-folder prompt
            refresh(siv, state, names);
        }
        Err(err) => show_error(siv, &format!("Cannot create folder: {err}")),
    }
}

/// Show a dismissible error layer without closing the dialog.
fn show_error(siv: &mut Cursive, message: &str) {
    siv.add_layer(
        Dialog::text(message).title("Error").button("OK", |siv| {
            siv.pop_layer();
        }),
    );
}

/// Pick the directory the dialog should open in.
fn resolve_start_dir(requested: Option<PathBuf>) -> PathBuf {
    let start = requested
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .filter(|p| p.is_dir())
        .unwrap_or_else(default_root);
    start.canonicalize().unwrap_or(start)
}

/// A last-resort starting directory when nothing else is usable.
fn default_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("C:\\")
    } else {
        PathBuf::from("/")
    }
}

/// The default dialog title for a given configuration.
fn default_title(object_type: ObjectType, io_mode: IoMode) -> String {
    match (object_type, io_mode) {
        (ObjectType::File, IoMode::Read) => "Open File",
        (ObjectType::File, IoMode::Write) => "Save File",
        (ObjectType::Directory, IoMode::Read) => "Select Directory",
        (ObjectType::Directory, IoMode::Write) => "Select or Create Directory",
    }
    .to_string()
}

/// The label for the confirming action button.
fn submit_label(object_type: ObjectType, io_mode: IoMode) -> &'static str {
    match (object_type, io_mode) {
        (ObjectType::File, IoMode::Read) => "Open",
        (ObjectType::File, IoMode::Write) => "Save",
        (ObjectType::Directory, _) => "Choose",
    }
}

/// A view wrapper that requests a size proportional to the space offered by
/// its parent, clamped to a usable range.
///
/// Because cursive recomputes layout on every terminal resize, wrapping the
/// dialog content in this makes the dialog grow and shrink with the terminal
/// instead of being pinned to fixed dimensions.
struct Proportional<V> {
    inner: V,
    width_ratio: f32,
    height_ratio: f32,
    min: Vec2,
    max: Vec2,
}

impl<V> Proportional<V> {
    fn new(inner: V, width_ratio: f32, height_ratio: f32) -> Self {
        Proportional {
            inner,
            width_ratio,
            height_ratio,
            min: Vec2::new(MIN_SIZE.0, MIN_SIZE.1),
            max: Vec2::new(MAX_SIZE.0, MAX_SIZE.1),
        }
    }
}

impl<V: View> ViewWrapper for Proportional<V> {
    cursive::wrap_impl!(self.inner: V);

    fn wrap_required_size(&mut self, constraint: Vec2) -> Vec2 {
        let scaled = Vec2::new(
            (constraint.x as f32 * self.width_ratio) as usize,
            (constraint.y as f32 * self.height_ratio) as usize,
        );
        // At least `min`, at most `max`, and never more than is on offer.
        let desired = scaled.or_max(self.min).or_min(self.max).or_min(constraint);
        // Let the child lay itself out within the size we will hand it.
        self.inner.required_size(desired);
        desired
    }
}
