# Windows artwork

HomeStore-large.png is the approved colored scanner/warehouse illustration,
stored as a compact transparent 256x256 PNG. HomeStore-small.png is a
matching simplified scanner-only illustration, at 128x128. The ICO generator
uses the small illustration for 16, 20, 24, 32, 40 and 48 px frames, and
the large illustration for 64, 96, 128 and 256 px frames. It preserves alpha.
The same ICO is embedded in the EXE, used in the tray, and supplied to NSIS.
Optional HomeStore.ico or --icon PATH overrides both source images.

## Release verification

Current builds are unsigned. The builder logs SHA-256 for the EXE and installer;
CI publishes both hashes in its build log. A hash identifies the exact file,
not its safety. If a security product blocks a build, do not disable its
protection or add an exclusion. Submit the exact file and detection report to
the vendor for analysis. Authenticode signing requires a trusted signing
certificate and is not configured in this repository. No installer behavior
is changed merely to suppress a security detection.
