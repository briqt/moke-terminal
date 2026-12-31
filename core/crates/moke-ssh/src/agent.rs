// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One connection per login. Never retry a sign request on another agent.

use russh::keys::{
    Error,
    agent::{
        AgentIdentity, AgentSessionBinding,
        client::{AgentClient, AgentStream},
    },
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

pub(crate) type Client = AgentClient<Box<dyn AgentStream + Send + Unpin>>;
const CONNECT: Duration = Duration::from_secs(2);
const LIST: Duration = Duration::from_secs(5);

#[derive(Default, Clone)]
pub enum Agent {
    #[default]
    Disabled,
    #[cfg(test)]
    Memory(std::sync::Arc<std::sync::Mutex<Option<tokio::io::DuplexStream>>>),
    /// Use SSH_AUTH_SOCK or the platform default if unset.
    System,
    /// A resolved socket or local named pipe. Never falls back to another agent.
    Path(PathBuf),
    /// Named pipes only. Versions of PuTTY before 0.75 are unsupported.
    #[cfg(windows)]
    Pageant,
}

async fn connect(path: &Path) -> Option<Client> {
    #[cfg(unix)]
    let future = AgentClient::connect_uds(path);
    #[cfg(windows)]
    let future = AgentClient::connect_named_pipe(pipe_name(path)?);
    timeout(CONNECT, future)
        .await
        .ok()?
        .ok()
        .map(AgentClient::dynamic)
}

#[cfg(any(windows, test))]
fn pipe_name(path: &Path) -> Option<String> {
    const PREFIX: &str = r"\\.\pipe\";
    let name = path.to_str()?.replace('/', "\\");
    if !name.get(..PREFIX.len())?.eq_ignore_ascii_case(PREFIX)
        || name[PREFIX.len()..]
            .split('\\')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    Some(name)
}

fn configured_socket(path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    path.filter(|p| !p.is_empty()).map(PathBuf::from)
}

#[cfg(windows)]
async fn pageant() -> Option<Client> {
    // The generic stream can fall back to a synchronous window message
    // on the runtime worker. Select the pipe transport explicitly.
    let pipe = timeout(
        Duration::from_secs(3),
        pageant::namedpipes::PageantStream::new(),
    )
    .await
    .ok()?
    .ok()?;
    Some(AgentClient::connect(pipe).dynamic())
}

impl Agent {
    async fn open(&self) -> Option<Client> {
        match self {
            Self::Disabled => None,
            #[cfg(test)]
            Self::Memory(socket) => {
                Some(AgentClient::connect(socket.lock().unwrap().take()?).dynamic())
            }
            Self::Path(path) => connect(path).await,
            #[cfg(windows)]
            Self::Pageant => pageant().await,
            Self::System => {
                if let Some(path) = configured_socket(std::env::var_os("SSH_AUTH_SOCK")) {
                    return connect(&path).await;
                }
                #[cfg(unix)]
                {
                    None
                }
                #[cfg(windows)]
                match connect(Path::new(r"\\.\pipe\openssh-ssh-agent")).await {
                    Some(agent) => Some(agent),
                    None => pageant().await,
                }
            }
        }
    }

    pub(crate) async fn identities(
        &self,
        binding: Option<&AgentSessionBinding>,
    ) -> Option<(Client, Vec<AgentIdentity>)> {
        let mut client = self.open().await?;
        let keys = timeout(LIST, async {
            if let Some(binding) = binding {
                match client.bind_session(binding, false).await {
                    // Agents without this extension can still hold ordinary keys.
                    Ok(()) | Err(Error::AgentFailure) => (),
                    Err(e) => return Err(e),
                }
            }
            client.request_identities().await
        })
        .await
        .ok()?
        .ok()?;
        Some((client, keys))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::runtime::block_on;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::{ClientOptions, ServerOptions},
    };

    fn pipe(test: &str) -> PathBuf {
        PathBuf::from(format!(
            r"\\.\pipe\moke-lab-test-{}-{test}",
            std::process::id()
        ))
    }

    #[test]
    fn busy_pipe_times_out() {
        block_on(async {
            let path = pipe("busy");
            let _server = ServerOptions::new()
                .first_pipe_instance(true)
                .max_instances(1)
                .create(&path)
                .unwrap();
            let _occupied = ClientOptions::new().open(&path).unwrap();
            let start = tokio::time::Instant::now();
            assert!(
                timeout(CONNECT * 2, connect(&path))
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(start.elapsed() >= CONNECT);
        });
    }

    #[test]
    fn pipe_break_in_reply_discards_the_agent() {
        block_on(async {
            let path = pipe("break");
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&path)
                .unwrap();
            let agent = Agent::Path(path);
            let serve = async {
                server.connect().await.unwrap();
                assert_eq!(server.read_u32().await.unwrap(), 1);
                assert_eq!(server.read_u8().await.unwrap(), 11);
                server.write_all(&[0, 0, 0, 5, 12]).await.unwrap();
                drop(server);
            };
            let (_, got) = timeout(LIST * 2, async {
                tokio::join!(serve, agent.identities(None))
            })
            .await
            .unwrap();
            assert!(got.is_none());
        });
    }

    #[test]
    fn pipe_refusal_keeps_next_request_usable() {
        block_on(async {
            let path = pipe("refuse");
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&path)
                .unwrap();
            let serve = async {
                server.connect().await.unwrap();
                for kind in [13, 11] {
                    let n = server.read_u32().await.unwrap();
                    assert!((1..1024).contains(&n));
                    let mut message = vec![0; n as usize];
                    server.read_exact(&mut message).await.unwrap();
                    assert_eq!(message[0], kind);
                    if kind == 13 {
                        server.write_all(&[0, 0, 0, 1, 5]).await.unwrap();
                    } else {
                        server
                            .write_all(&[0, 0, 0, 5, 12, 0, 0, 0, 0])
                            .await
                            .unwrap();
                    }
                }
                // Keep the server open until the client has read the last frame.
                let _ = server.read_u8().await;
            };
            let use_agent = async {
                let mut client = connect(&path).await.unwrap();
                let key=ssh_key::PublicKey::from_openssh("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMy1lo7CjNSoWnX+sMU5VckXR4LhG8/uQg2h23X+hNvx").unwrap();
                let reply = client.sign_request(&key.into(), None, vec![1]).await;
                assert!(matches!(reply, Err(Error::AgentFailure)));
                assert!(client.request_identities().await.unwrap().is_empty());
            };
            timeout(LIST * 2, async { tokio::join!(serve, use_agent) })
                .await
                .unwrap();
        });
    }
}

#[cfg(test)]
mod paths {
    use super::*;

    #[test]
    fn pipe_names_cannot_change_namespaces() {
        for name in [
            r"\\.\pipe\..\other",
            "//./pipe/./name",
            "//./pipe/a/../b",
            "//./pipe/",
            "//./pipe//name",
            "//./pipe/name/",
            "//host/pipe/a",
        ] {
            assert!(pipe_name(Path::new(name)).is_none(), "{name}");
        }
        assert_eq!(
            pipe_name(Path::new("//./PIPE/team/key")).unwrap(),
            r"\\.\PIPE\team\key"
        );
    }

    #[test]
    fn empty_socket_uses_the_platform_default() {
        assert_eq!(configured_socket(Some("".into())), configured_socket(None));
        assert_eq!(
            configured_socket(Some("agent".into())),
            Some("agent".into())
        );
    }
}
