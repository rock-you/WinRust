use super::*;

#[test]
fn bare_drive_targets_open_the_drive_root() {
    for (line, expected) in [
        ("C:", r"C:\"),
        ("c:", r"c:\"),
        ("D:", r"D:\"),
        (r#""C:""#, r"C:\"),
        ("  C:  ", r"C:\"),
        (r"C:\", r"C:\"),
        ("C:relative", "C:relative"),
        ("1:", "1:"),
        ("shell:startup", "shell:startup"),
        ("cmd", "cmd"),
    ] {
        assert_eq!(command_parts(line), (expected.into(), String::new()), "{line}");
    }
    assert_eq!(command_parts("C: arg"), ("C:".into(), "arg".into()));
    assert_eq!(command_parts("notepad file.txt"), ("notepad".into(), "file.txt".into()));
}
