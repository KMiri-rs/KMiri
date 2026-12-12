//@error-in-other-file: KMiri does not model a reset
//@compile-flags: -Zkmiri-toml=dev/test_utils/i8042.toml

//! The i8042 (see i8042-keyboard-mouse) can reset the machine, which KMiri
//! cannot do: the reset command is reported.

#[path = "../../../dev/test_utils/i8042.rs"]
mod i8042;

fn main() {
    i8042::command(0xfe);
}
