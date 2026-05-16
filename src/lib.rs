//! A cross-platform filesystem browsing dialog for the [`cursive`] TUI library.
//!
//! [`FileDialog`] builds a file picker shaped like the dialogs found in QT or
//! GTK: a navigable directory listing, a location field, a name field and the
//! usual action buttons. It supports picking either a [file](ObjectType::File)
//! or a [directory](ObjectType::Directory), in [read](IoMode::Read) or
//! [write](IoMode::Write) mode, and can create new folders while browsing.
//!
//! The chosen path is delivered through the [`on_submit`](FileDialog::on_submit)
//! callback; [`on_cancel`](FileDialog::on_cancel) fires when the user backs out.
//!
//! ```no_run
//! use cursive_fs::{FileDialog, IoMode, ObjectType};
//!
//! let mut siv = cursive::default();
//! let dialog = FileDialog::new()
//!     .title("Open a Rust source file")
//!     .object_type(ObjectType::File)
//!     .io_mode(IoMode::Read)
//!     .extension_filter(&["rs"])
//!     .on_submit(|siv, path| {
//!         siv.add_layer(cursive::views::Dialog::info(path.display().to_string()));
//!     })
//!     .build();
//! siv.add_layer(dialog);
//! siv.run();
//! ```

mod dialog;
mod fs;

pub use dialog::FileDialog;

/// What kind of filesystem object the user is asked to pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectType {
    /// The user selects a file. Directories are only used for navigation.
    File,
    /// The user selects a directory.
    Directory,
}

/// Whether the dialog selects an existing object or designates one to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoMode {
    /// The selected object must already exist.
    Read,
    /// The user may pick an existing object (confirming an overwrite) or name
    /// a new one. New directories can be created while browsing.
    Write,
}
