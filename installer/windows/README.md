# Windows artwork

HomeStore.jpg is the approved scanner-and-shelves artwork resized to 256x256
and JPEG-compressed for repository transfer. The build tool produces 16, 20,
24, 32, 40, 48, 64, 96, 128, and 256 pixel ICO frames automatically.
An optional HomeStore.ico in this directory overrides the generated ICO.
Use --icon PATH for a custom full-quality ICO. Both the application PE
resource and NSIS setup use the same icon. No icon dependency at runtime.
