// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Some servers close the entire connection on a long string in an exec request.
//! Keep generated scripts in channel data. Leave user commands to the login shell.

use crate::SshError;
use ssh_key::encoding::base64::{Base64, Encoding};
use zeroize::Zeroizing;

pub(crate) const INLINE: usize = 1024;
pub(crate) const READY: &[u8] = b"__MOKE_STDIN_V1__";

// Only fixed syntax and a byte count go in the request. No login-shell
// escapes or nested single quotes are needed inside the outer single
// quotes. The dot preserves trailing newlines through command substitution.
// Count bytes in a subshell so the program inherits the original locale.
const PIPE: &str = r##"sh -c '
p=$(tr -d "#" | base64 -d && printf .) || exit 125
(LC_ALL=C; [ "${#p}" -eq "$1" ]) || exit 125
exec sh -c "${p%.}"
' moke "##;

// A terminal must retain stdin. Read short canonical lines up to the exact
// boundary and restore its original modes before the first user keystroke.
const TERMINAL: &str = r##"exec sh -c '
[ "$(printf QQ== | base64 -d)" = A ] || exit 125
mode=$(stty -g) && stty -echo -echonl || exit 125
printf "%s%s" __MOKE_ STDIN_V1__
p=$(
    data=
    while IFS= read -r line; do
        case "$line" in
            "#.") printf "%s" "$data" | base64 -d && printf .; exit;;
            "#"*) data="$data${line#?}";;
            *) exit 125;;
        esac
    done
    exit 125
) || exit 125
stty "$mode" || exit 125
(LC_ALL=C; [ "${#p}" -eq "$1" ]) || exit 125
exec sh -c "${p%.}"
' moke "##;

pub(crate) struct Script {
    pub request: String,
    pub input: Zeroizing<Vec<u8>>,
}

impl Script {
    pub fn new(command: &str, terminal: bool) -> Result<Self, SshError> {
        if command.as_bytes().contains(&0) {
            return Err(SshError::protocol("invalid script"));
        }
        let prefix = if terminal { TERMINAL } else { PIPE };
        let request = format!("{prefix}{}", command.len() + 1);
        let body = Zeroizing::new(Base64::encode_string(command.as_bytes()));
        let mut input = Zeroizing::new(Vec::with_capacity(body.len() + body.len() / 96 + 5));
        for line in body.as_bytes().chunks(192) {
            input.push(b'#');
            input.extend_from_slice(line);
            input.push(b'\n');
        }
        if terminal {
            input.extend_from_slice(b"#.\n");
        }
        Ok(Self { request, input })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_short_and_the_body_never_looks_like_shell_input() {
        let text = "printf '%s' 'one\n二\\three'\n".repeat(3200);
        for terminal in [false, true] {
            let script = Script::new(&text, terminal).unwrap();
            assert!(script.request.len() <= INLINE);
            assert!(!script.request.contains("three"));
            assert!(
                !script
                    .request
                    .as_bytes()
                    .windows(READY.len())
                    .any(|s| s == READY)
            );
            for line in script.input.split_inclusive(|b| *b == b'\n') {
                assert!(line.len() <= 255 && line[0] == b'#');
                assert!(
                    line[1..]
                        .iter()
                        .all(|c| c.is_ascii_alphanumeric() || b"+/=.\n".contains(c))
                );
            }
        }
        assert!(Script::new("one\0two", false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_runs_only_the_complete_program_and_preserves_text() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let text = "quotes ' \" \\ 中文\n\n";
        let source = format!(
            "printf %s '{}'\n#{}\n\n",
            text.replace('\'', "'\\''"),
            "x".repeat(5000)
        );
        let script = Script::new(&source, false).unwrap();
        let run = |input: &[u8]| {
            let mut child = Command::new("sh")
                .args(["-c", &script.request])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            child.wait_with_output().unwrap()
        };
        let complete = run(&script.input);
        assert!(complete.status.success());
        assert_eq!(complete.stdout, text.as_bytes());
        // A whole number of encoded blocks still decodes cleanly.
        let cut = run(&script.input[..194]);
        assert!(!cut.status.success() && cut.stdout.is_empty());
    }
}
