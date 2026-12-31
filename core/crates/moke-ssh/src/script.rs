// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Some servers close the entire connection on a long string in an exec request.
//! On those connections only, carry long generated scripts in channel data.

use crate::SshError;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use ssh_key::encoding::base64::{Base64, Encoding};
use zeroize::Zeroizing;

pub(crate) const INLINE: usize = 1024;
// Linux with 4 KiB pages limits each exec argument to 128 KiB including
// the terminating NUL. The decoded script is one argument of sh -c.
const MAX_ARGUMENT: usize = 128 * 1024;

// Only fixed syntax, a byte count and a terminal nonce go in the request. No login-shell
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
// Parse the entire compound command before signaling readiness. Keep
// case patterns outside command substitutions on older sh.
const TERMINAL: &str = r##"exec sh -c '
{
[ "$(printf QQ== | base64 -d)" = A ] || exit 125
mode=$(stty -g) && stty -echo -echonl || exit 125
printf "%s%s" "$2" "$3"
data=
while :; do
    IFS= read -r line || exit 125
    case "$line" in
        "#.") break;;
        "#"*) data="$data${line#?}";;
        *) exit 125;;
    esac
done
stty "$mode" || exit 125
p=$(printf "%s" "$data" | base64 -d 2>/dev/null && printf .) || exit 125
(LC_ALL=C; [ "${#p}" -eq "$1" ]) || exit 125
exec sh -c "${p%.}"
}
' moke "##;

pub(crate) struct Script {
    pub request: String,
    pub ready: Option<String>,
    pub input: Zeroizing<Vec<u8>>,
}

impl Script {
    pub fn new(command: &str, terminal: bool) -> Result<Self, SshError> {
        if command.len() >= MAX_ARGUMENT || command.as_bytes().contains(&0) {
            return Err(SshError::protocol("invalid script"));
        }
        let prefix = if terminal { TERMINAL } else { PIPE };
        let mut request = format!("{prefix}{}", command.len() + 1);
        let ready = if terminal {
            let mut bytes = [0; 16];
            SystemRandom::new()
                .fill(&mut bytes)
                .map_err(|_| SshError::Callback)?;
            let token = format!("{:032x}", u128::from_be_bytes(bytes));
            // Echoing the literal request cannot complete this handshake.
            let (left, right) = token.split_at(16);
            request.push_str(&format!(" {left} {right}"));
            Some(token)
        } else {
            None
        };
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
        Ok(Self {
            request,
            ready,
            input,
        })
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
            if let Some(token) = &script.ready {
                assert!(!script.request.contains(token));
                assert_ne!(script.ready, Script::new(&text, true).unwrap().ready);
            }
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
        assert!(Script::new(&"a".repeat(MAX_ARGUMENT - 1), true).is_ok());
        assert!(Script::new(&"a".repeat(MAX_ARGUMENT), false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn terminal_runs_only_a_complete_script_and_keeps_the_first_key() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let literal = "中文 'quote' \"double\" \\ end";
        let source = format!(
            "#{}\nprintf '%s\\n' '{}'\nIFS= read -r first; printf '%s\\n' \"$first\"\n\n",
            "x".repeat(62_000),
            literal.replace('\'', "'\\''")
        );
        let script = Script::new(&source, true).unwrap();
        let run = |input: &[u8], code: &str| {
            let mut child = Command::new("python3")
                .args([
                    "-I",
                    "tests/terminal_receiver.py",
                    &script.request,
                    script.ready.as_deref().unwrap(),
                    code,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(result.status.success());
            result.stdout
        };
        let mut input = script.input.to_vec();
        input.extend_from_slice(b"q\n");
        assert_eq!(run(&input, "0"), format!("{literal}\nq\n").as_bytes());
        assert!(run(b"#!!!!\n#.\n", "125").is_empty());
        assert!(run(b"#ZWNobyBiYWQK\n#.\n", "125").is_empty());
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
