#![forbid(unsafe_code)]

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, net::UnixStream},
    process::ExitCode,
};

use mango_core::ipc::MAX_REPLY_BYTES;

const USAGE: &str = "Usage: mmsg <command> [args...]";
const HELP: &str = r#"
One-shot queries (get):
  get version
  get cursorpos
  get keymode
  get keyboardlayout
  get last_open_surface [monitor]
  get monitor <name>
  get focusing-client
  get client <id>
  get tag <monitor> <index>
  get all-clients
  get all-monitors
  get all-devices
  get all-layers
  get all-tags
  get layouts
  get tags <monitor>
  dispatch <func>[,arg...] [client,<id>]

Watch streams:
  watch monitor <name>
  watch focusing-client
  watch client <id>
  watch tags <monitor>
  watch all-monitors
  watch all-tags
  watch all-clients
  watch all-devices
  watch keymode
  watch keyboardlayout
  watch last_open_surface [monitor]

MANGO_INSTANCE_SIGNATURE specifies the compositor IPC socket path."#;

// Mango's C client allows 4096 bytes including the final NUL in its buffer.
const MAX_REQUEST_BYTES: usize = 4095;

fn request_bytes(first: &OsStr, args: impl IntoIterator<Item = OsString>) -> io::Result<Vec<u8>> {
    let mut request = Vec::new();
    for (index, argument) in std::iter::once(first.to_owned()).chain(args).enumerate() {
        let argument = argument.as_bytes();
        if argument.contains(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an argument contains a newline",
            ));
        }
        let separator = usize::from(index != 0);
        let remaining = MAX_REQUEST_BYTES - 1 - request.len();
        if separator > remaining || argument.len() > remaining - separator {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "command too long",
            ));
        }
        if separator != 0 {
            request.push(b' ');
        }
        request.extend_from_slice(argument);
    }
    request.push(b'\n');
    Ok(request)
}

fn exchange(mut socket: UnixStream, request: &[u8], output: impl Write) -> io::Result<()> {
    socket.write_all(request)?;
    copy_replies(BufReader::new(socket), output)
}

fn copy_replies(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        match input
            .by_ref()
            .take(MAX_REPLY_BYTES as u64 + 1)
            .read_until(b'\n', &mut line)?
        {
            0 => return Ok(()),
            len if len > MAX_REPLY_BYTES => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "IPC reply too long",
                ));
            }
            _ => {}
        }
        match output.write_all(&line).and_then(|()| output.flush()) {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            result => result?,
        }
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(first) = args.next() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, USAGE));
    };
    if matches!(first.to_str(), Some("--help" | "-h" | "help")) {
        writeln!(io::stdout().lock(), "{USAGE}\n{HELP}")?;
        return Ok(());
    }

    let socket_path = env::var_os("MANGO_INSTANCE_SIGNATURE").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "MANGO_INSTANCE_SIGNATURE is not set. Did you run 'mmsg' in mango?",
        )
    })?;
    let request = request_bytes(&first, args)?;
    let socket = UnixStream::connect(&socket_path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("connecting to {socket_path:?}: {error}"),
        )
    })?;
    exchange(socket, &request, io::stdout().lock())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mmsg: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsStr,
        io::{BufRead, BufReader, Cursor, Write},
        os::unix::net::UnixStream,
        thread,
    };

    use super::{MAX_REPLY_BYTES, MAX_REQUEST_BYTES, copy_replies, exchange, request_bytes};

    #[test]
    fn keeps_mango_dispatch_arguments_on_one_line() {
        let command = request_bytes(
            OsStr::new("dispatch"),
            ["movewin,10,100".into(), "client,4".into()],
        )
        .unwrap();

        assert_eq!(command, b"dispatch movewin,10,100 client,4\n");
    }

    #[test]
    fn rejects_multiline_and_oversized_commands() {
        assert!(request_bytes(OsStr::new("get"), ["version\nget layouts".into()]).is_err());
        let limit = "x".repeat(MAX_REQUEST_BYTES - 1);
        assert_eq!(
            request_bytes(OsStr::new(&limit), []).unwrap().len(),
            MAX_REQUEST_BYTES
        );
        assert!(request_bytes(OsStr::new(&limit), ["next".into()]).is_err());
    }

    #[test]
    fn reply_limit_applies_to_each_frame_and_rejects_an_oversized_reply() {
        let mut frame = vec![b'a'; MAX_REPLY_BYTES];
        *frame.last_mut().unwrap() = b'\n';
        let mut output = Vec::new();
        copy_replies(Cursor::new([&frame[..], &frame[..]].concat()), &mut output).unwrap();
        assert_eq!(output.len(), 2 * MAX_REPLY_BYTES);

        let oversized = vec![b'a'; MAX_REPLY_BYTES + 1];
        output.clear();
        let error = copy_replies(Cursor::new(oversized), &mut output).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(output.is_empty());
    }

    #[test]
    fn returns_each_watch_frame_and_keeps_the_final_reply() {
        let (client, server) = UnixStream::pair().unwrap();
        let worker = thread::spawn(move || {
            let mut server = BufReader::new(server);
            let mut command = String::new();
            server.read_line(&mut command).unwrap();
            assert_eq!(command, "watch all-tags\n");
            server.get_mut().write_all(b"{\"update\":1}\n").unwrap();
            server
                .get_mut()
                .write_all(b"{\"update\":2}\n{\"end\":true}")
                .unwrap();
        });

        let mut output = Vec::new();
        exchange(client, b"watch all-tags\n", &mut output).unwrap();
        worker.join().unwrap();
        assert_eq!(output, b"{\"update\":1}\n{\"update\":2}\n{\"end\":true}");
    }
}
