# Windows artwork

HomeStore-large.png is the approved colored scanner/warehouse illustration,
stored as a compact transparent 256x256 PNG. HomeStore-small.png is a
matching simplified scanner-only illustration, at 128x128. The ICO generator
uses the small illustration for 16, 20, 24, 32, 40 and 48 px frames, and
the large illustration for 64, 96, 128 and 256 px frames. It preserves alpha.
The same ICO is embedded in the EXE, used in the tray, and supplied to NSIS.
Optional HomeStore.ico or --icon PATH overrides both source images.
