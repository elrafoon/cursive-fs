//! Interactive demo of `cursive-fs`.
//!
//! Run with `cargo run --example pick`, then:
//!   o - open an existing file
//!   s - save a file (write mode, with overwrite confirmation)
//!   d - choose or create a directory
//!   q - quit

use cursive::views::{Dialog, TextView};
use cursive_fs::{FileDialog, IoMode, ObjectType};

fn main() {
    let mut siv = cursive::default();

    siv.add_layer(
        Dialog::around(TextView::new(
            "cursive-fs demo\n\n\
             o - open a file\n\
             s - save a file\n\
             d - choose a directory\n\
             q - quit",
        ))
        .title("cursive-fs"),
    );

    siv.add_global_callback('q', |siv| siv.quit());

    siv.add_global_callback('o', |siv| {
        siv.add_layer(
            FileDialog::new()
                .title("Open File")
                .object_type(ObjectType::File)
                .io_mode(IoMode::Read)
                .on_submit(|siv, path| {
                    siv.add_layer(Dialog::info(format!("Opening: {}", path.display())));
                })
                .build(),
        );
    });

    siv.add_global_callback('s', |siv| {
        siv.add_layer(
            FileDialog::new()
                .title("Save File")
                .object_type(ObjectType::File)
                .io_mode(IoMode::Write)
                .on_submit(|siv, path| {
                    siv.add_layer(Dialog::info(format!("Saving to: {}", path.display())));
                })
                .build(),
        );
    });

    siv.add_global_callback('d', |siv| {
        siv.add_layer(
            FileDialog::new()
                .title("Choose Directory")
                .object_type(ObjectType::Directory)
                .io_mode(IoMode::Write)
                .on_submit(|siv, path| {
                    siv.add_layer(Dialog::info(format!("Directory: {}", path.display())));
                })
                .build(),
        );
    });

    siv.run();
}
