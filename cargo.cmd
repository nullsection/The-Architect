@echo off
rem Runs the Rust toolchain that tools\setup.ps1 puts in .toolchain, or else the
rem installed one: .\cargo build --release --workspace
setlocal
if not exist "%~dp0.toolchain\cargo\bin\cargo.exe" (
    cargo.exe %*
    goto :done
)
set "RUSTUP_HOME=%~dp0.toolchain\rustup"
set "CARGO_HOME=%~dp0.toolchain\cargo"
set "PATH=%CARGO_HOME%\bin;%PATH%"
"%CARGO_HOME%\bin\cargo.exe" %*
:done
exit /b %errorlevel%
