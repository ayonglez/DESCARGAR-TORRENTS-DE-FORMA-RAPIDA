@echo off
title Rust BitTorrent Downloader - Modo Turbo Extremo
echo ========================================================
echo   Iniciando Rust Torrent Downloader en MODO TURBO
echo   Peers maximos: 150  ^|  Ventana: 128  ^|  Subida max: 8 MB/s
echo ========================================================
echo.
"%~dp0target\release\rust_torrent.exe" -m 150 --request-window 128 --upload-limit 8 %*
pause
