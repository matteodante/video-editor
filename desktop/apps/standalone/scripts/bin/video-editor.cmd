@echo off
rem The app's command line. Add this folder to PATH to call it from anywhere.
setlocal
set ELECTRON_RUN_AS_NODE=1
"%~dp0..\..\..\Video Editor.exe" "%~dp0..\mcp\launcher.mjs" %*
exit /b %errorlevel%
