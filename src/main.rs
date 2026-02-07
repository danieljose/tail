use std::collections::VecDeque;
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::process;
use std::thread;
use std::time::Duration;

#[derive(Clone)]
enum CountSpec {
    Last(usize),      // last N (default)
    FromStart(usize), // +N: starting from line/byte N (1-based)
}

#[derive(Clone)]
enum Mode {
    Lines(CountSpec),
    Bytes(CountSpec),
}

struct Config {
    mode: Mode,
    follow: bool,
    follow_name: bool, // -F: follow by name (reopen)
    retry: bool,
    sleep_interval: f64,
    pid: Option<u32>,
    quiet: bool,
    verbose: bool,
    files: Vec<String>,
}

fn print_usage() {
    eprintln!("Usage: tail [OPTION]... [FILE]...");
    eprintln!("Print the last 10 lines of each FILE to standard output.");
    eprintln!("With more than one FILE, precede each with a header giving the file name.");
    eprintln!("With no FILE, or when FILE is -, read standard input.");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  -n NUM, --lines=NUM    output the last NUM lines (default 10)");
    eprintln!("  -n +NUM               output starting with line NUM");
    eprintln!("  -c NUM, --bytes=NUM    output the last NUM bytes");
    eprintln!("  -c +NUM               output starting with byte NUM");
    eprintln!("  -f, --follow           output appended data as the file grows");
    eprintln!("  -F                     same as --follow=name --retry");
    eprintln!("      --retry            keep trying to open a file if it is inaccessible");
    eprintln!("  -s NUM, --sleep-interval=NUM");
    eprintln!("                         with -f, sleep NUM seconds between iterations (default 1.0)");
    eprintln!("      --pid=PID          with -f, terminate after process PID dies");
    eprintln!("  -q, --quiet, --silent  never output headers giving file names");
    eprintln!("  -v, --verbose          always output headers giving file names");
    eprintln!("  -NUM                   same as -n NUM");
    eprintln!("      --help             display this help and exit");
}

fn parse_num(s: &str, option: &str) -> usize {
    let s = s.trim();
    let (num_str, multiplier) = if s.ends_with("GB") {
        (&s[..s.len() - 2], 1_000_000_000usize)
    } else if s.ends_with("G") {
        (&s[..s.len() - 1], 1_073_741_824usize)
    } else if s.ends_with("MB") {
        (&s[..s.len() - 2], 1_000_000usize)
    } else if s.ends_with("M") {
        (&s[..s.len() - 1], 1_048_576usize)
    } else if s.ends_with("kB") {
        (&s[..s.len() - 2], 1_000usize)
    } else if s.ends_with("K") {
        (&s[..s.len() - 1], 1_024usize)
    } else if s.ends_with("b") {
        (&s[..s.len() - 1], 512usize)
    } else {
        (s, 1usize)
    };

    match num_str.parse::<usize>() {
        Ok(n) => n.saturating_mul(multiplier),
        Err(_) => {
            eprintln!("tail: invalid number of {option}: '{s}'");
            process::exit(1);
        }
    }
}

fn parse_count_spec(s: &str, option: &str) -> CountSpec {
    if let Some(rest) = s.strip_prefix('+') {
        CountSpec::FromStart(parse_num(rest, option))
    } else {
        CountSpec::Last(parse_num(s, option))
    }
}

fn require_arg<'a>(args: &'a [String], i: &mut usize, option: &str) -> &'a str {
    *i += 1;
    match args.get(*i) {
        Some(v) => v.as_str(),
        None => {
            eprintln!("tail: option '{option}' requires an argument");
            process::exit(1);
        }
    }
}

fn parse_args() -> Config {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mode = Mode::Lines(CountSpec::Last(10));
    let mut follow = false;
    let mut follow_name = false;
    let mut retry = false;
    let mut sleep_interval = 1.0f64;
    let mut pid: Option<u32> = None;
    let mut quiet = false;
    let mut verbose = false;
    let mut files: Vec<String> = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--help" => {
                print_usage();
                process::exit(0);
            }
            "-f" | "--follow" => follow = true,
            "-F" => {
                follow = true;
                follow_name = true;
                retry = true;
            }
            "--retry" => retry = true,
            "-q" | "--quiet" | "--silent" => quiet = true,
            "-v" | "--verbose" => verbose = true,
            "-n" => {
                let val = require_arg(&args, &mut i, "-n");
                mode = Mode::Lines(parse_count_spec(val, "lines"));
            }
            "-c" => {
                let val = require_arg(&args, &mut i, "-c");
                mode = Mode::Bytes(parse_count_spec(val, "bytes"));
            }
            "-s" => {
                let val = require_arg(&args, &mut i, "-s");
                sleep_interval = match val.parse() {
                    Ok(v) if v >= 0.0 => v,
                    _ => {
                        eprintln!("tail: invalid number of seconds: '{val}'");
                        process::exit(1);
                    }
                };
            }
            s if s.starts_with("--lines=") => {
                mode = Mode::Lines(parse_count_spec(&s["--lines=".len()..], "lines"));
            }
            s if s.starts_with("--bytes=") => {
                mode = Mode::Bytes(parse_count_spec(&s["--bytes=".len()..], "bytes"));
            }
            s if s.starts_with("--sleep-interval=") => {
                let val = &s["--sleep-interval=".len()..];
                sleep_interval = match val.parse() {
                    Ok(v) if v >= 0.0 => v,
                    _ => {
                        eprintln!("tail: invalid number of seconds: '{val}'");
                        process::exit(1);
                    }
                };
            }
            s if s.starts_with("--pid=") => {
                let val = &s["--pid=".len()..];
                pid = Some(match val.parse() {
                    Ok(p) => p,
                    Err(_) => {
                        eprintln!("tail: invalid PID: '{val}'");
                        process::exit(1);
                    }
                });
            }
            s if s.starts_with("--follow=") => {
                follow = true;
                match &s["--follow=".len()..] {
                    "descriptor" => follow_name = false,
                    "name" => follow_name = true,
                    v => {
                        eprintln!("tail: invalid argument '{v}' for '--follow'");
                        process::exit(1);
                    }
                }
            }
            // -NUM shorthand
            s if s.starts_with('-') && s.len() > 1 && s[1..].chars().all(|c| c.is_ascii_digit()) => {
                mode = Mode::Lines(CountSpec::Last(parse_num(&s[1..], "lines")));
            }
            // +NUM shorthand
            s if s.starts_with('+') && s.len() > 1 && s[1..].chars().all(|c| c.is_ascii_digit()) => {
                mode = Mode::Lines(CountSpec::FromStart(parse_num(&s[1..], "lines")));
            }
            s if s.starts_with('-') && !s.starts_with("--") && s.len() > 1 => {
                // Combined short flags like -fq, -qf, etc.
                let mut consumed = false;
                for ch in s[1..].chars() {
                    match ch {
                        'f' => follow = true,
                        'F' => { follow = true; follow_name = true; retry = true; }
                        'q' => quiet = true,
                        'v' => verbose = true,
                        _ => {
                            if !consumed {
                                eprintln!("tail: invalid option -- '{ch}'");
                                eprintln!("Try 'tail --help' for more information.");
                                process::exit(1);
                            }
                        }
                    }
                    consumed = true;
                }
            }
            _ => files.push(arg.to_string()),
        }
        i += 1;
    }

    if files.is_empty() {
        files.push("-".to_string());
    }

    Config {
        mode,
        follow,
        follow_name,
        retry,
        sleep_interval,
        pid,
        quiet,
        verbose,
        files,
    }
}

fn tail_last_lines(reader: impl Read, count: usize, out: &mut impl Write) -> io::Result<()> {
    if count == 0 {
        return Ok(());
    }
    let buf = BufReader::new(reader);
    let mut ring: VecDeque<String> = VecDeque::with_capacity(count);
    for line in buf.lines() {
        let line = line?;
        if ring.len() == count {
            ring.pop_front();
        }
        ring.push_back(line);
    }
    for line in &ring {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn tail_from_line(reader: impl Read, start: usize, out: &mut impl Write) -> io::Result<()> {
    let buf = BufReader::new(reader);
    let skip = if start > 0 { start - 1 } else { 0 };
    for line in buf.lines().skip(skip) {
        let line = line?;
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn tail_last_bytes(reader: impl Read, count: usize, out: &mut impl Write) -> io::Result<()> {
    if count == 0 {
        return Ok(());
    }
    let mut reader = BufReader::new(reader);
    let mut ring: VecDeque<u8> = VecDeque::with_capacity(count);
    let mut buffer = [0u8; 8192];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        for &b in &buffer[..n] {
            if ring.len() == count {
                ring.pop_front();
            }
            ring.push_back(b);
        }
    }
    let bytes: Vec<u8> = ring.into_iter().collect();
    out.write_all(&bytes)?;
    Ok(())
}

fn tail_from_byte_seek(mut reader: impl Read, start: usize, out: &mut impl Write) -> io::Result<()> {
    let skip = if start > 0 { start - 1 } else { 0 };
    // Skip bytes
    let mut remaining = skip;
    let mut buffer = [0u8; 8192];
    while remaining > 0 {
        let to_read = remaining.min(buffer.len());
        let n = reader.read(&mut buffer[..to_read])?;
        if n == 0 {
            return Ok(());
        }
        remaining -= n;
    }
    // Copy rest
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
    }
    Ok(())
}

fn process_file(reader: impl Read, mode: &Mode, out: &mut impl Write) -> io::Result<()> {
    match mode {
        Mode::Lines(CountSpec::Last(n)) => tail_last_lines(reader, *n, out),
        Mode::Lines(CountSpec::FromStart(n)) => tail_from_line(reader, *n, out),
        Mode::Bytes(CountSpec::Last(n)) => tail_last_bytes(reader, *n, out),
        Mode::Bytes(CountSpec::FromStart(n)) => tail_from_byte_seek(reader, *n, out),
    }
}

fn is_pid_alive(pid: u32) -> bool {
    // On Windows, check if process exists via handle
    #[cfg(windows)]
    {
        use std::ptr;
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() || handle == ptr::null_mut() {
                false
            } else {
                CloseHandle(handle);
                true
            }
        }
    }
    #[cfg(not(windows))]
    {
        // On Unix, signal 0 checks existence
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
}

fn follow_file(path: &str, config: &Config, out: &mut impl Write) -> io::Result<()> {
    let sleep_dur = Duration::from_secs_f64(config.sleep_interval);

    if config.follow_name {
        // Follow by name: reopen the file each time
        let mut last_size: u64 = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        loop {
            if let Some(pid) = config.pid {
                if !is_pid_alive(pid) {
                    return Ok(());
                }
            }
            thread::sleep(sleep_dur);

            let meta = match fs::metadata(path) {
                Ok(m) => m,
                Err(_) => {
                    if config.retry {
                        continue;
                    }
                    return Ok(());
                }
            };
            let cur_size = meta.len();

            if cur_size > last_size {
                if let Ok(mut f) = File::open(path) {
                    f.seek(SeekFrom::Start(last_size))?;
                    let mut buffer = [0u8; 8192];
                    loop {
                        let n = f.read(&mut buffer)?;
                        if n == 0 {
                            break;
                        }
                        out.write_all(&buffer[..n])?;
                        out.flush()?;
                    }
                }
                last_size = cur_size;
            } else if cur_size < last_size {
                // File was truncated, re-read from beginning
                eprintln!("tail: {path}: file truncated");
                if let Ok(mut f) = File::open(path) {
                    let mut buffer = [0u8; 8192];
                    loop {
                        let n = f.read(&mut buffer)?;
                        if n == 0 {
                            break;
                        }
                        out.write_all(&buffer[..n])?;
                        out.flush()?;
                    }
                }
                last_size = cur_size;
            }
        }
    } else {
        // Follow by descriptor: keep the file open
        let mut f = File::open(path)?;
        let end = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(end))?;

        loop {
            if let Some(pid) = config.pid {
                if !is_pid_alive(pid) {
                    return Ok(());
                }
            }
            thread::sleep(sleep_dur);

            let mut buffer = [0u8; 8192];
            loop {
                let n = f.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buffer[..n])?;
                out.flush()?;
            }
        }
    }
}

fn main() {
    let config = parse_args();
    let multiple = config.files.len() > 1;
    let print_headers = (multiple || config.verbose) && !config.quiet;
    let mut first = true;
    let mut had_error = false;
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for file in &config.files {
        if print_headers {
            if !first {
                let _ = writeln!(out);
            }
            let name = if file == "-" { "standard input" } else { file.as_str() };
            let _ = writeln!(out, "==> {name} <==");
        }
        first = false;

        let result = if file == "-" {
            process_file(io::stdin().lock(), &config.mode, &mut out)
        } else {
            match File::open(file) {
                Ok(f) => process_file(f, &config.mode, &mut out),
                Err(e) => {
                    let _ = out.flush();
                    eprintln!("tail: {file}: {e}");
                    had_error = true;
                    continue;
                }
            }
        };

        if let Err(e) = result {
            if e.kind() == io::ErrorKind::BrokenPipe {
                process::exit(0);
            }
            let _ = out.flush();
            eprintln!("tail: {file}: {e}");
            had_error = true;
        }
    }

    let _ = out.flush();

    // Follow mode: only follow the last file (GNU behavior)
    if config.follow {
        let last_file = config.files.last().unwrap();
        if last_file == "-" {
            // Follow stdin - just read continuously
            let stdin = io::stdin();
            let mut reader = stdin.lock();
            let mut buffer = [0u8; 8192];
            let sleep_dur = Duration::from_secs_f64(config.sleep_interval);
            loop {
                if let Some(pid) = config.pid {
                    if !is_pid_alive(pid) {
                        break;
                    }
                }
                match reader.read(&mut buffer) {
                    Ok(0) => {
                        let _ = out.flush();
                        thread::sleep(sleep_dur);
                    }
                    Ok(n) => {
                        let _ = out.write_all(&buffer[..n]);
                        let _ = out.flush();
                    }
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => break,
                    Err(_) => break,
                }
            }
        } else {
            if let Err(e) = follow_file(last_file, &config, &mut out) {
                if e.kind() != io::ErrorKind::BrokenPipe {
                    eprintln!("tail: {last_file}: {e}");
                    had_error = true;
                }
            }
        }
    }

    if had_error {
        process::exit(1);
    }
}
