@echo off
rem Build (first time only takes a few minutes) and start DocumentsNetwork.
rem --samples downloads four public datasets (about 65 MB in total, first time only).
cd /d "%~dp0app"
where cargo >nul 2>nul
if errorlevel 1 (
    echo Rust is not installed. See https://rustup.rs/
    pause
    exit /b 1
)
cargo run --release --locked -- --data ..\0_data --samples %*
if errorlevel 1 pause
