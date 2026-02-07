# tail - Print Last Lines for Windows

POSIX `tail` command implemented in Rust. Drop-in replacement for GNU `tail` on Windows.

## Usage

```
tail [OPTION]... [FILE]...
```

Prints the last 10 lines of each FILE. With no FILE, or when FILE is `-`, reads standard input.

## Options

| Option | Description |
|--------|-------------|
| `-n NUM`, `--lines=NUM` | Output the last NUM lines (default 10) |
| `-n +NUM` | Output starting with line NUM |
| `-c NUM`, `--bytes=NUM` | Output the last NUM bytes |
| `-c +NUM` | Output starting with byte NUM |
| `-f`, `--follow` | Output appended data as the file grows |
| `-F` | Same as `--follow=name --retry` |
| `--follow=descriptor\|name` | Follow by file descriptor or by name |
| `--retry` | Keep trying to open a file if inaccessible |
| `-s NUM`, `--sleep-interval=NUM` | With `-f`, sleep NUM seconds between iterations (default 1.0) |
| `--pid=PID` | With `-f`, terminate after process PID dies |
| `-q`, `--quiet`, `--silent` | Never output headers giving file names |
| `-v`, `--verbose` | Always output headers giving file names |
| `-NUM` | Same as `-n NUM` |
| `+NUM` | Same as `-n +NUM` |
| `--help` | Display help |

NUM may have a multiplier suffix: `b` (512), `kB` (1000), `K` (1024), `MB` (1000000), `M` (1048576), `GB`, `G`.

## Examples

```bash
# Last 10 lines (default)
tail file.txt

# Last 5 lines
tail -5 file.txt
tail -n 5 file.txt

# From line 100 onwards
tail -n +100 file.txt
tail +100 file.txt

# Last 1K bytes
tail -c 1K file.txt

# Follow a log file in real time
tail -f /var/log/app.log

# Follow by name (survives log rotation)
tail -F /var/log/app.log

# Multiple files
tail -n 3 file1.txt file2.txt
```

## Build

```bash
cargo build --release
```

The binary will be at `target/release/tail.exe`.

## Live-coded with Claude Code

This project was live-coded with [Claude Code](https://claude.ai/claude-code) (Claude Opus 4.6) in a single session.

## License

MIT
