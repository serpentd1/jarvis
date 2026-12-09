@echo off
cd /d "%~dp0"
if exist studio\target\release\JarvisStudio.exe (
  start "" studio\target\release\JarvisStudio.exe
) else (
  echo Jarvis Studio n'est pas encore compile : lance "cargo build --release" dans le dossier studio.
  pause
)
