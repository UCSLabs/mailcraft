// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

/// Import and print are defined in files of their own, and stand where they always did.
#[test]
fn the_commands_of_the_file_menu_are_in_their_order() {
    let registry = super::registry();
    let first: Vec<&str> = registry.all().iter().map(|s| s.id).take(16).collect();
    assert_eq!(
        first,
        [
            "file.new",
            "file.open",
            "file.save",
            "file.saveAs",
            "file.import",
            "file.importFolderTree",
            "file.importPst",
            "file.exportMessage",
            "file.print",
            "file.saveAsPdf",
            "file.exportFolder",
            "file.exportCalendar",
            "file.exportContacts",
            "file.info",
            "file.encryption",
            "file.options",
        ]
    );
}
