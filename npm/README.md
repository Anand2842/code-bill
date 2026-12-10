# devmeter (npm bootstrap)

`npx devmeter init` — downloads the native DevMeter binary for your
platform, verifies its SHA-256 checksum, installs it to `~/.devmeter/bin`,
and runs the requested command. No app code runs from Node; all accounting
is done by the native Rust binary. See the main repository README for the
full product documentation.
