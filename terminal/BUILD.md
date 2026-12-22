# Сборка HomeStore Terminal

Терминал — самостоятельный Rust-бинарник, обращающийся к API сервера HomeStore. Сервер, браузер, Node.js и локальная база данных на клиенте не требуются.

## Готовые сборки

После успешной публикации тега релиза загрузите соответствующий бинарник и файл SHA256 из [GitHub Releases](https://github.com/WebmiRU/HomeStore-API/releases). Linux ARM64: `HomeStore-Terminal-linux-aarch64` (GNU/Linux, glibc). На одноплатном компьютере предпочтительнее готовый бинарник, а не компиляция на 2 ГБ RAM.

```sh
uname -m
dpkg --print-architecture
sha256sum -c HomeStore-Terminal-linux-aarch64.sha256
chmod +x HomeStore-Terminal-linux-aarch64
./HomeStore-Terminal-linux-aarch64 --server http://192.168.1.120:8082
```

Ожидаемая архитектура: aarch64 / arm64. Адрес сервера приведён в качестве примера; подставьте IP компьютера с HomeStore.

## Windows x64 (PowerShell)

Установите [Rust](https://rustup.rs/) и MSVC Build Tools с компонентом Desktop development with C++. Из корня репозитория:

```powershell
cargo test --locked -p homestore-terminal
cargo build --locked --release -p homestore-terminal
.\target\release\homestore-terminal.exe --server http://127.0.0.1:8082
```

## Linux: нативная сборка x64 и ARM64

Установите Rust через rustup и инструменты сборки (Debian/Ubuntu):

```sh
sudo apt update
sudo apt install -y build-essential pkg-config git
cargo test --locked -p homestore-terminal
cargo build --locked --release -p homestore-terminal
./target/release/homestore-terminal --server http://192.168.1.120:8082
```

Команды cargo выполняются из корня репозитория. При нативной сборке под ARM64 на ARM64 Linux отдельный target не нужен.

## Кросс-сборка ARM64 на ПК x64 (Linux или WSL2)

На Windows можно использовать WSL2 с Debian/Ubuntu. Установите Rust внутри Linux, не используйте Windows-версию cargo. Из корня репозитория (например, в WSL: `cd /mnt/d/projects/HomeStore-API`):

```sh
sudo apt update
sudo apt install -y build-essential pkg-config gcc-aarch64-linux-gnu libc6-dev-arm64-cross
rustup target add aarch64-unknown-linux-gnu
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc cargo build --locked --release -p homestore-terminal --target aarch64-unknown-linux-gnu
```

Результат: `target/aarch64-unknown-linux-gnu/release/homestore-terminal`. Сборка предназначена для 64-битного GNU/Linux (не ARM32, не Alpine). Для старых дистрибутивов предпочтительнее бинарник CI, собранный на Ubuntu 22.04; при кросс-сборке на более новой системе возможна несовместимость версии glibc.

## Перенос на плату

Например, из PowerShell после кросс-сборки в WSL (IP платы и имя пользователя замените своими):

```powershell
scp .\target\aarch64-unknown-linux-gnu\release\homestore-terminal user@192.168.1.50:~/
ssh user@192.168.1.50
```

На плате:

```sh
chmod +x ~/homestore-terminal
~/homestore-terminal --server http://192.168.1.120:8082
```

Чтобы подключиться с другой машины, HomeStore должен слушать LAN-интерфейс (например, 0.0.0.0), а межсетевой экран — разрешать порт HomeStore в доверенной локальной сети. Не открывайте порт всему интернету. Для многопользовательского режима с паролем предпочтителен HTTPS; флаг --allow-insecure-http используйте только в явно доверенной сети. 127.0.0.1 на плате означает саму плату, не Windows-ПК.

См. также [управление терминалом](README.md) и [установку Debian на Orange Pi 3 LTS](ORANGE-PI-3-LTS.md).
