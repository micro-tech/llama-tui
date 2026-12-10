@echo off
setlocal
cd /d "%~dp0"

set "SRC=target\release\llama-tui.exe"
set "DSTDIR=D:\llama"
set "DST=%DSTDIR%\llama-tui.exe"
set "CFG=%DSTDIR%\llama-tui.toml"
set "EXAMPLE=llama-tui.example.toml"

echo Building llama-tui release...
cargo build --release
if errorlevel 1 goto :fail_build

if not exist "%SRC%" goto :fail_missing_exe

if not exist "%DSTDIR%" (
    echo Creating %DSTDIR% ...
    mkdir "%DSTDIR%"
    if errorlevel 1 goto :fail_mkdir
)

tasklist /FI "IMAGENAME eq llama-tui.exe" 2>nul | find /I "llama-tui.exe" >nul
if not errorlevel 1 echo Warning: llama-tui.exe is running; the copy may fail if the file is locked. Close the TUI and rerun if it does.

echo Copying %SRC% to %DST% ...
copy /Y "%SRC%" "%DST%" >nul
if errorlevel 1 goto :fail_copy

if exist "%CFG%" (
    echo Keeping existing config %CFG%
) else (
    if not exist "%EXAMPLE%" goto :fail_missing_example
    echo Installing example config to %CFG% ...
    copy "%EXAMPLE%" "%CFG%" >nul
    if errorlevel 1 goto :fail_config_copy
    echo Edit %CFG% for your model and paths before first start.
)

echo.
echo Done. Installed %DST%
echo Next steps:
echo   cd /d %DSTDIR%
echo   llama-tui.exe install-task
echo   llama-tui.exe status
if /I "%~1"=="--pause" pause
exit /b 0

:fail_build
echo Error: cargo build --release failed.
goto :fail

:fail_missing_exe
echo Error: %SRC% not found after build.
goto :fail

:fail_mkdir
echo Error: could not create %DSTDIR%.
goto :fail

:fail_copy
echo Error: copy to %DST% failed. If llama-tui is running, close it and rerun.
goto :fail

:fail_missing_example
echo Error: %EXAMPLE% not found, and no config exists at %CFG%.
goto :fail

:fail_config_copy
echo Error: could not copy %EXAMPLE% to %CFG%.
goto :fail

:fail
if /I "%~1"=="--pause" pause
exit /b 1
