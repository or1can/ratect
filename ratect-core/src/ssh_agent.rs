// Copyright 2026 Orican Ltd.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! A minimal in-process ssh-agent, serving a fixed set of private keys read
//! from files over a private Unix socket.
//!
//! This is what makes a `build_ssh` entry's `paths` work — forwarding
//! explicit private key files into an image build with no ssh-agent running
//! on the host at all, which is the normal situation in CI. BuildKit's
//! `sshforward` service bridges each forwarded stream to *anything that
//! speaks the ssh-agent protocol*, so serving that protocol ourselves is
//! indistinguishable from forwarding a real agent — which is precisely what
//! Go BuildKit's own `sshprovider` does with `x/crypto`'s `agent.NewKeyring`.
//! Private keys never leave this process: only signatures cross the socket.
//!
//! Deliberately **self-contained** — no configuration, engine, or Docker
//! types appear here, so this module could be lifted out and published (or
//! offered upstream to `bollard`) as-is. Same standing constraint the
//! `dockerignore` crate is kept under. That's also why nothing below names
//! Ratect in an error message.
//!
//! This is not a full agent. Two request types get real answers —
//! `SSH_AGENTC_REQUEST_IDENTITIES` and `SSH_AGENTC_SIGN_REQUEST` — and
//! everything else (add, remove, lock, unlock, smartcard, extensions)
//! answers `SSH_AGENT_FAILURE`, which is all an SSH *client* performing
//! public-key authentication ever needs.
//!
//! Wire formats and constants are from [RFC 9987](https://www.rfc-editor.org/rfc/rfc9987),
//! the SSH agent protocol.
//!
//! Two implementation notes that are easy to undo by accident. The accept
//! loop owns its connections in a `tokio::task::JoinSet` rather than
//! detaching them, so dropping the [`Keyring`] aborts the connections it is
//! *already* serving and not merely the loop — an established client does
//! not care that the socket file has been unlinked. That matches every other
//! `tokio::spawn` in `ratect-core`, where the handle is owned and aborted; a
//! bare detached spawn is the thing to look twice at. And the loop never
//! gives up on an `accept` error, because most are per-connection or
//! transient and quietly serving nothing for the rest of a build surfaces
//! much later as an unexplained authentication failure.
//!
//! Unix-only, since what it serves on is a Unix socket: off Unix,
//! [`Keyring::start`] refuses, and the protocol half below it is compiled but
//! unused. A Windows agent would listen on a named pipe instead.

// Everything past `Keyring::start` is reached only through its Unix form, so
// off Unix it is all dead by construction; Linux clippy still lints it.
#![cfg_attr(not(unix), allow(dead_code))]

#[cfg(unix)]
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::Arc;

use anyhow::{Context, Result};
use signature::Signer;
use ssh_key::private::{Ed25519Keypair, KeypairData, RsaKeypair};
use ssh_key::{Algorithm, HashAlg, PrivateKey, Signature};
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};

/// Generic failure response — the answer to every request this agent
/// doesn't implement, and to any request it can't satisfy (RFC 9987 §5.1).
const SSH_AGENT_FAILURE: u8 = 5;
/// "List the keys you hold" (RFC 9987 §5.2). No contents.
const SSH_AGENTC_REQUEST_IDENTITIES: u8 = 11;
/// The answer to [`SSH_AGENTC_REQUEST_IDENTITIES`] (RFC 9987 §5.2).
const SSH_AGENT_IDENTITIES_ANSWER: u8 = 12;
/// "Sign this data with the key having this public blob" (RFC 9987 §5.3).
const SSH_AGENTC_SIGN_REQUEST: u8 = 13;
/// The answer to [`SSH_AGENTC_SIGN_REQUEST`] (RFC 9987 §5.3).
const SSH_AGENT_SIGN_RESPONSE: u8 = 14;

/// Sign an RSA key's data under `rsa-sha2-256` rather than the legacy
/// SHA-1 `ssh-rsa` algorithm (RFC 9987 §5.3).
const SSH_AGENT_RSA_SHA2_256: u32 = 0x0000_0002;
/// Sign an RSA key's data under `rsa-sha2-512` (RFC 9987 §5.3).
const SSH_AGENT_RSA_SHA2_512: u32 = 0x0000_0004;

/// The largest request this agent will read, matching OpenSSH's own agent
/// limit. A sign request carries only a session-identifier-derived blob, so
/// anything approaching this is a broken or hostile client rather than a
/// legitimately large message — and without a ceiling, a four-byte length
/// prefix would let one allocate up to 4 GiB.
const MAX_MESSAGE_LENGTH: usize = 256 * 1024;

/// The socket's file name inside this agent's own private directory. Kept
/// short on purpose — see [`MAX_SOCKET_PATH_LENGTH`].
const SOCKET_FILE_NAME: &str = "agent";

/// Prefixes each agent's own directory, so a stray one is attributable to
/// whoever left it behind. **The only place in this module that names the
/// program embedding it** — deliberately a constant so lifting the module
/// out is a one-line change rather than a search for stray branding.
const DIRECTORY_NAME_PREFIX: &str = "ratect-ssh-";

/// A conservative ceiling on the socket path's length. A Unix socket
/// address is a fixed-size `sun_path` buffer — 104 bytes on macOS, 108 on
/// Linux — so a path longer than this fails to bind with an error that says
/// nothing about why. macOS's per-user `TMPDIR` is already ~50 characters
/// deep, which is what makes this worth checking rather than assuming.
const MAX_SOCKET_PATH_LENGTH: usize = 100;

/// A running agent: a private directory containing a Unix socket, a set of
/// loaded private keys, and the task accepting connections on it.
///
/// The socket grants signing to anything that can connect to it, so the
/// directory holding it is created with `0700` permissions and a name no
/// other process can predict. Dropping this removes the socket and the
/// directory, and aborts both the accept loop *and* every connection it is
/// still serving (see `serve`) — so an agent lives exactly as long as the
/// value representing it, with no window in which an already-connected
/// client can still obtain signatures.
#[derive(Debug)]
pub struct Keyring {
    directory: PathBuf,
    socket_path: PathBuf,
    server: tokio::task::JoinHandle<()>,
}

impl Keyring {
    /// Loads every key in `key_files` and starts serving them.
    ///
    /// Fails if any key can't be read, is protected by a passphrase, uses an
    /// algorithm this agent can't sign with, or is an RSA key whose
    /// components don't make a key it can sign with — all of which are reported
    /// here, up front, rather than as an opaque authentication failure
    /// inside a build minutes later.
    #[cfg(unix)]
    pub async fn start(key_files: &[PathBuf]) -> Result<Self> {
        let keys = load_keys(key_files)?;
        let directory = create_private_directory()?;
        let socket_path = directory.join(SOCKET_FILE_NAME);

        // From here on the directory exists, so every failure has to remove
        // it again — otherwise a bind failure leaks an empty directory into
        // the temporary directory on every attempt.
        let result = check_socket_path_length(&socket_path).and_then(|()| {
            let listener = UnixListener::bind(&socket_path)
                .with_context(|| format!("Failed to listen on '{}'", socket_path.display()))?;
            restrict_socket_to_owner(&socket_path)?;
            Ok(listener)
        });
        let listener = match result {
            Ok(listener) => listener,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&directory);
                return Err(error);
            }
        };

        let server = tokio::spawn(serve(listener, Arc::new(keys)));
        Ok(Self {
            directory,
            socket_path,
            server,
        })
    }

    /// See the Unix form: off Unix there's no socket to serve on, so this
    /// refuses before reading any key.
    #[cfg(not(unix))]
    pub async fn start(_key_files: &[PathBuf]) -> Result<Self> {
        anyhow::bail!("Serving keys as an ssh-agent is only supported on Unix hosts")
    }

    /// Where this agent is listening — the value to hand to anything
    /// expecting an `SSH_AUTH_SOCK`.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for Keyring {
    fn drop(&mut self) {
        self.server.abort();
        // Best effort: the directory is this process's own, uniquely named,
        // and holds nothing but the socket, so a failure to remove it leaks
        // an empty directory rather than anything meaningful.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// One private key this agent will sign with, alongside the public blob a
/// client identifies it by and the comment `ssh-add -l` displays.
#[derive(Debug)]
struct LoadedKey {
    blob: Vec<u8>,
    comment: String,
    key: PrivateKey,
    /// The key as this module signs with it, built and validated once at
    /// load; `None` for an ECDSA key, which `ssh-key` signs.
    own: Option<OwnKey>,
}

/// A key this module signs with through its own algorithm crate rather
/// than through `ssh-key` 0.6, whose features for these algorithms would
/// compile a version with an advisory against it: `rsa` 0.9
/// (RUSTSEC-2023-0071) and `curve25519-dalek` 4 (RUSTSEC-2026-0620).
enum OwnKey {
    /// See [`rsa_private_key`].
    Rsa(rsa::PrivateKey),
    /// See [`ed25519_signing_key`].
    Ed25519(ed25519_dalek::SigningKey),
}

/// The secret halves stay out of `{:?}`, as `ssh-key`'s own keys keep
/// theirs out.
impl std::fmt::Debug for OwnKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Rsa(_) => "Rsa(..)",
            Self::Ed25519(_) => "Ed25519(..)",
        })
    }
}

fn load_keys(key_files: &[PathBuf]) -> Result<Vec<LoadedKey>> {
    key_files.iter().map(|path| load_key(path)).collect()
}

/// `path` as a message quotes it: a key's path comes from configuration, so
/// each control character in it is escaped as `char::escape_debug` writes it
/// (#770) — `ratect_core::ui::printable`'s rule, restated rather than
/// imported so this module stays extractable.
fn shown(path: &Path) -> String {
    let mut out = String::new();
    for c in path.display().to_string().chars() {
        if c.is_control() {
            out.extend(c.escape_debug());
        } else {
            out.push(c);
        }
    }
    out
}

fn load_key(path: &Path) -> Result<LoadedKey> {
    let key = PrivateKey::read_openssh_file(path)
        .with_context(|| format!("Failed to read the SSH private key '{}'", shown(path)))?;

    if key.is_encrypted() {
        // Go BuildKit's own keyring doesn't handle these either (its
        // `ssh.ParseRawPrivateKey` call carries a `TODO: prompt
        // passphrase?`), so refusing is parity rather than a shortfall —
        // and a build has no terminal to prompt on in any case.
        anyhow::bail!(
            "The SSH private key '{}' is protected by a passphrase, which this agent \
             cannot use — load it into a running ssh-agent and forward that instead, \
             or use a key with no passphrase",
            shown(path)
        );
    }

    match key.key_data() {
        KeypairData::Ed25519(_) | KeypairData::Rsa(_) | KeypairData::Ecdsa(_) => {}
        _ => anyhow::bail!(
            "The SSH private key '{}' uses the algorithm '{}', which this agent \
             cannot sign with — Ed25519, RSA and ECDSA keys are supported",
            shown(path),
            key.algorithm()
        ),
    }

    LoadedKey::new(key).with_context(|| {
        format!(
            "This agent cannot use the SSH private key '{}'",
            shown(path)
        )
    })
}

impl LoadedKey {
    /// The only way to build one, so an RSA or Ed25519 key always carries
    /// the key [`sign`] needs. Built here rather than per request, so a key
    /// that can't sign is refused at load, naming its file, instead of
    /// failing mid-build.
    fn new(key: PrivateKey) -> Result<Self> {
        let blob = key
            .public_key()
            .to_bytes()
            .context("Failed to encode its public key")?;
        let own = match key.key_data() {
            KeypairData::Rsa(keypair) => Some(OwnKey::Rsa(
                rsa_private_key(keypair)
                    .context("Its RSA components don't make a key this agent can sign with")?,
            )),
            KeypairData::Ed25519(keypair) => Some(OwnKey::Ed25519(ed25519_signing_key(keypair)?)),
            _ => None,
        };
        Ok(Self {
            blob,
            comment: key.comment().to_string(),
            key,
            own,
        })
    }
}

/// Creates this agent's own directory under the system temporary directory,
/// readable and traversable only by the current user.
///
/// The name is unpredictable *and* the mode is restrictive, which together
/// are what keep the socket private: the system temporary directory is
/// world-writable, so a predictable name would let another local user
/// pre-create the path, and a permissive mode would let them connect to the
/// socket and sign with these keys for as long as the build runs.
#[cfg(unix)]
fn create_private_directory() -> Result<PathBuf> {
    // Half a UUID: 48 bits of unpredictability, while keeping the socket
    // path comfortably inside `sun_path` (see `MAX_SOCKET_PATH_LENGTH`).
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let directory = std::env::temp_dir().join(format!("{DIRECTORY_NAME_PREFIX}{}", &suffix[..12]));

    // `create` (not `create_all`) fails rather than reusing an existing
    // directory, so a name collision — or another user having got there
    // first — is an error instead of a silently shared socket directory.
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .with_context(|| format!("Failed to create '{}'", directory.display()))?;

    Ok(directory)
}

/// Narrows the socket file itself to `0600`, so it is the *second*
/// independent barrier rather than relying on its directory alone.
///
/// `bind` creates the socket under the process umask — commonly `022`,
/// which leaves it world-readable at `0755`. The enclosing `0700` directory
/// already makes that unreachable, and this makes it unreachable a second
/// way. OpenSSH's own `ssh-agent` takes exactly this pair of precautions
/// (`mkdtemp` for the directory, `umask(0177)` around the bind for the
/// socket); doing only one of the two leaves the whole protection resting
/// on a single `mode` argument.
///
/// Applied after binding rather than by setting the umask, because the
/// umask is process-global and this process is multi-threaded — a
/// concurrent `create`/`open` anywhere else would silently inherit it. The
/// window where the socket exists at its umask-derived mode is covered by
/// the directory, which is created restrictive before the bind.
#[cfg(unix)]
fn restrict_socket_to_owner(socket_path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("Failed to restrict access to '{}'", socket_path.display()))
}

fn check_socket_path_length(socket_path: &Path) -> Result<()> {
    let length = socket_path.as_os_str().len();
    if length > MAX_SOCKET_PATH_LENGTH {
        anyhow::bail!(
            "The socket path '{}' is {} characters long, which is too long for a Unix \
             socket — set TMPDIR to a shorter directory",
            socket_path.display(),
            length
        );
    }
    Ok(())
}

/// How long to wait before accepting again after an error that isn't a
/// single connection going wrong — long enough that a listener which is
/// genuinely broken can't spin the CPU for the rest of the build, short
/// enough to be invisible if the condition clears.
const ACCEPT_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(100);

/// Accepts connections until the task is dropped, serving each one
/// concurrently.
///
/// Connections are spawned into a `tokio::task::JoinSet` this task owns,
/// which is what makes the agent stop when [`Keyring`] is dropped: aborting
/// this task drops the set, which aborts every connection still open. A
/// detached `tokio::spawn` per connection would leave clients able to keep
/// requesting signatures after the build that needed them had finished —
/// and would break the guarantee that an agent lives exactly as long as the
/// value representing it.
///
/// Accept errors never end the loop. Most are per-connection
/// (`ECONNABORTED`) or transient resource limits (`EMFILE`), and a build's
/// later `RUN --mount=type=ssh` steps still need an agent — quietly serving
/// nothing for the rest of the build is the worst available outcome, since
/// it surfaces as an unexplained authentication failure much later.
#[cfg(unix)]
async fn serve(listener: UnixListener, keys: Arc<Vec<LoadedKey>>) {
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let keys = Arc::clone(&keys);
                    connections.spawn(async move {
                        if let Err(error) = serve_connection(stream, &keys).await {
                            tracing::debug!(%error, "ssh-agent connection failed");
                        }
                    });
                }
                Err(error) => {
                    let transient = matches!(
                        error.kind(),
                        ErrorKind::ConnectionAborted | ErrorKind::Interrupted
                    );
                    tracing::debug!(%error, "ssh-agent failed to accept a connection");
                    if !transient {
                        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    }
                }
            },
            // Reap finished connections, so the set doesn't grow for the
            // whole life of the agent. Disabled when empty, where
            // `join_next` resolves to `None` immediately.
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

/// Serves one client until it disconnects. Every message is a four-byte
/// big-endian length followed by that many bytes, in both directions (RFC
/// 9987 §4).
#[cfg(unix)]
async fn serve_connection(mut stream: UnixStream, keys: &[LoadedKey]) -> std::io::Result<()> {
    loop {
        let mut length = [0u8; 4];
        match stream.read_exact(&mut length).await {
            Ok(_) => {}
            // The client hung up between messages, which is how an ordinary
            // session ends rather than a failure.
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        }

        let length = u32::from_be_bytes(length) as usize;
        if length == 0 || length > MAX_MESSAGE_LENGTH {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                format!("ssh-agent request length {length} is out of range"),
            ));
        }

        let mut request = vec![0u8; length];
        stream.read_exact(&mut request).await?;

        let response = respond(keys, &request);
        stream
            .write_all(&(response.len() as u32).to_be_bytes())
            .await?;
        stream.write_all(&response).await?;
        stream.flush().await?;
    }
}

/// Turns one request message (its type byte plus contents, without the
/// length prefix) into the response message to send back.
///
/// Anything unrecognized, malformed, or truncated becomes
/// `SSH_AGENT_FAILURE` — a client is entitled to send requests this agent
/// doesn't implement, and must get an answer rather than a dropped
/// connection.
fn respond(keys: &[LoadedKey], request: &[u8]) -> Vec<u8> {
    let mut reader = Reader::new(request);
    match reader.u8() {
        // Trailing bytes are ignored: this request has no contents, and a
        // client that sends some is still asking the same question.
        Some(SSH_AGENTC_REQUEST_IDENTITIES) => identities_answer(keys),
        Some(SSH_AGENTC_SIGN_REQUEST) => sign_response(keys, &mut reader).unwrap_or_else(failure),
        _ => failure(),
    }
}

fn failure() -> Vec<u8> {
    vec![SSH_AGENT_FAILURE]
}

fn identities_answer(keys: &[LoadedKey]) -> Vec<u8> {
    let mut response = vec![SSH_AGENT_IDENTITIES_ANSWER];
    response.extend_from_slice(&(keys.len() as u32).to_be_bytes());
    for key in keys {
        write_string(&mut response, &key.blob);
        write_string(&mut response, key.comment.as_bytes());
    }
    response
}

/// `None` for any request that can't be answered — malformed, naming a key
/// this agent doesn't hold, or asking for a signature algorithm it won't
/// produce — which [`respond`] turns into `SSH_AGENT_FAILURE`.
fn sign_response(keys: &[LoadedKey], reader: &mut Reader<'_>) -> Option<Vec<u8>> {
    let blob = reader.string()?;
    let data = reader.string()?;
    let flags = reader.u32()?;

    let key = keys.iter().find(|key| key.blob == blob)?;
    let signature = sign(key, data, flags)?;

    let mut response = vec![SSH_AGENT_SIGN_RESPONSE];
    write_string(&mut response, &signature);
    Some(response)
}

/// Signs `data`, returning the `string algorithm` + `string blob` pair RFC
/// 9987 §5.3 calls the signature — which is exactly what `ssh-key`'s own
/// `Signature` encodes to, so there's no separate wire format to assemble.
fn sign(key: &LoadedKey, data: &[u8], flags: u32) -> Option<Vec<u8>> {
    let signature = match &key.own {
        Some(OwnKey::Rsa(private_key)) => rsa_signature(private_key, data, flags)?,
        // Every other algorithm has exactly one signature format, and RFC
        // 9987's flags are defined only for RSA, so they're ignored here.
        Some(OwnKey::Ed25519(signing_key)) => {
            // `ed25519-dalek` 3's `Signer` is `signature` 3's, not the
            // `signature` 2 one imported above for `ssh-key`.
            use ed25519_dalek::Signer as _;
            let blob = signing_key.sign(data).to_bytes().to_vec();
            Signature::new(Algorithm::Ed25519, blob).ok()?
        }
        None => key.key.try_sign(data).ok()?,
    };
    Vec::<u8>::try_from(signature).ok()
}

/// Signs with an RSA key under whichever SHA-2 algorithm the client asked
/// for.
///
/// A request with neither flag set is asking for the legacy SHA-1 `ssh-rsa`
/// algorithm, which is refused: OpenSSH has disabled it by default on both
/// ends since 8.8 (2021), so a client still asking for it in an image build
/// is talking to something that would reject the signature anyway. This is a
/// deliberate, narrow divergence from Go BuildKit's keyring, which inherits
/// SHA-1 support from `x/crypto`.
///
/// Signing passes the operating system's RNG explicitly, through
/// `sign_with_rng`: with an RNG, `rsa` blinds the private-key
/// operation, the defence against the timing side channel
/// [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071)
/// describes. `rsa` 0.10 also moves to `crypto-bigint`'s constant-time
/// arithmetic, the advisory's fix, so blinding is a second line, not the
/// only one. Passing the RNG here keeps it from depending on a Cargo
/// feature: `rsa`'s RNG-less signing blinds only when its `getrandom`
/// feature is on, and signs unblinded without saying so when it isn't.
fn rsa_signature(private_key: &rsa::PrivateKey, data: &[u8], flags: u32) -> Option<Signature> {
    use rsa::sha2::{Digest, Sha256, Sha512};

    let mut rng = getrandom::SysRng;

    // A client sets exactly one of these; preferring the stronger one is
    // only a tie-break for a request that sets both. Signing borrows the
    // key rather than moving a copy into a `SigningKey`: `rsa` doesn't wipe
    // every precomputed value when a key is dropped.
    let (hash, blob) = if flags & SSH_AGENT_RSA_SHA2_512 != 0 {
        let padding = rsa::Pkcs1v15Sign::new::<Sha512>();
        (
            HashAlg::Sha512,
            private_key
                .sign_with_rng(&mut rng, padding, &Sha512::digest(data))
                .ok()?,
        )
    } else if flags & SSH_AGENT_RSA_SHA2_256 != 0 {
        let padding = rsa::Pkcs1v15Sign::new::<Sha256>();
        (
            HashAlg::Sha256,
            private_key
                .sign_with_rng(&mut rng, padding, &Sha256::digest(data))
                .ok()?,
        )
    } else {
        return None;
    };

    Signature::new(Algorithm::Rsa { hash: Some(hash) }, blob).ok()
}

/// Builds `ed25519-dalek`'s signing key from a parsed OpenSSH Ed25519
/// keypair, refusing one whose public half isn't its private half's.
///
/// `ssh-key` checks that itself only with its `ed25519` feature, which is
/// off: it would compile `ed25519-dalek` 2 and with it `curve25519-dalek`
/// 4, which RUSTSEC-2026-0620 covers. Without the check, the agent would
/// list one public key and sign for another, and every signature would
/// fail to verify mid-build. The seed is borrowed, not copied:
/// `SigningKey` wipes its own copy when dropped.
fn ed25519_signing_key(keypair: &Ed25519Keypair) -> Result<ed25519_dalek::SigningKey> {
    let signing_key = ed25519_dalek::SigningKey::from_bytes(keypair.private.as_ref());
    if signing_key.verifying_key().as_bytes() != keypair.public.as_ref() {
        anyhow::bail!("Its Ed25519 public key isn't its private key's");
    }
    Ok(signing_key)
}

/// Rebuilds the `rsa` crate's own private key from a parsed OpenSSH RSA
/// keypair's components.
///
/// `ssh-key` 0.6 has a `TryFrom<&RsaKeypair>` for this, behind its own
/// `rsa` feature, which is off: it builds an `rsa` 0.9 key, the version
/// RUSTSEC-2023-0071 covers, and in 0.6.7 (the latest release of that line)
/// it is **broken** anyway, passing the prime `p` twice instead of `p` and
/// `q`, so every real key is rejected. Fixed only on the unreleased 0.7
/// line; this stays until `ssh-key` 0.7 is published and adopted.
///
/// `from_components_with_wide_primes` validates the result (that `n` really
/// is `p * q`, and that `d` is consistent with `e`), so a key whose
/// components don't agree is refused at load rather than producing
/// signatures that never verify. `rsa` 0.10 refuses some keys 0.9 accepted
/// (a `d` not reduced below `n`, a repeated prime), and its error is kept as
/// the refusal's cause. The wide-primes constructor is used rather than
/// `from_components` so that unbalanced primes, which `from_components`
/// refuses when they don't each fit in half the modulus, still load. It
/// costs some speed on a handful of signatures per build. `rsa` asks that
/// the width be a fixed policy, never chosen by looking at a key's primes
/// or by retrying a refused key.
fn rsa_private_key(keypair: &RsaKeypair) -> Result<rsa::PrivateKey> {
    fn bytes<'a>(mpint: &'a ssh_key::Mpint, name: &str) -> Result<&'a [u8]> {
        mpint
            .as_positive_bytes()
            .with_context(|| format!("Its {name} is not a positive integer"))
    }
    // Every secret component at the modulus's precision, as `rsa` decodes a
    // PKCS#1 key itself, so none sizes to its own length. `e` is public.
    let bits = u32::try_from(bytes(&keypair.public.n, "modulus")?.len())? * 8;
    let component = |mpint: &ssh_key::Mpint, name: &str| -> Result<rsa::BoxedUint> {
        Ok(rsa::BoxedUint::from_be_slice(bytes(mpint, name)?, bits)?)
    };

    Ok(rsa::PrivateKey::from_components_with_wide_primes(
        component(&keypair.public.n, "modulus")?,
        rsa::BoxedUint::from_be_slice_vartime(bytes(&keypair.public.e, "public exponent")?),
        component(&keypair.private.d, "private exponent")?,
        vec![
            component(&keypair.private.p, "first prime")?,
            component(&keypair.private.q, "second prime")?,
        ],
    )?)
}

/// Reads the primitives RFC 9987 messages are built from: `byte`, `uint32`
/// (big-endian), and `string` (a `uint32` length followed by that many
/// bytes). Every read is bounds-checked and yields `None` on a truncated or
/// malformed message, so no request can panic the agent.
struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(count)?;
        let slice = self.bytes.get(self.offset..end)?;
        self.offset = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let length = self.u32()?;
        self.take(length as usize)
    }
}

fn write_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

#[cfg(test)]
#[path = "ssh_agent_tests.rs"]
mod tests;
