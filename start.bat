@echo off
rem Build (first time only takes a few minutes) and start DocumentsNetwork.
cd /d "%~dp0app"
where cargo >nul 2>nul
if errorlevel 1 (
    echo Rust is not installed. See https://rustup.rs/
    pause
    exit /b 1
)
cargo run --release --locked -- --data ..\0_data %*
if errorlevel 1 pause
