@echo off
title KanoAyu OneDrive Client レガシーOS(ReactOS/NT5.2)向け導入ツール
echo ============================================================
echo   KanoAyu OneDrive Client 導入バッチ (ReactOS / LiberNT対応)
echo ============================================================
echo.
set "ARCH_DIR=Portable_x86"
if /I "%PROCESSOR_ARCHITECTURE%"=="AMD64" set "ARCH_DIR=Portable_x64"
if /I "%PROCESSOR_ARCHITEW6432%"=="AMD64" set "ARCH_DIR=Portable_x64"

echo 検出アーキテクチャ用フォルダー: %ARCH_DIR%
set "SRC_EXE=%~dp0%ARCH_DIR%\KanoAyuOneDrive.exe"
if not exist "%SRC_EXE%" (
    echo [エラー] %SRC_EXE% が見つかりません。
    echo ZIP を展開したフォルダー内でこのバッチを実行してください。
    pause
    exit /b 1
)

set "DEST_DIR=%ProgramFiles%\KanoAyu OneDrive Client"
echo インストール先: %DEST_DIR%
if not exist "%DEST_DIR%" mkdir "%DEST_DIR%"

copy /Y "%SRC_EXE%" "%DEST_DIR%\KanoAyuOneDrive.exe" >nul
if exist "%~dp0Readme.txt" copy /Y "%~dp0Readme.txt" "%DEST_DIR%\Readme.txt" >nul
if exist "%~dp0LICENSE.txt" copy /Y "%~dp0LICENSE.txt" "%DEST_DIR%\LICENSE.txt" >nul
if exist "%~dp0THIRD_PARTY_NOTICES.txt" copy /Y "%~dp0THIRD_PARTY_NOTICES.txt" "%DEST_DIR%\THIRD_PARTY_NOTICES.txt" >nul
if exist "%~dp0uninstall_and_reset.bat" copy /Y "%~dp0uninstall_and_reset.bat" "%DEST_DIR%\uninstall_and_reset.bat" >nul

echo エクスプローラー連携 (.odstub 関連付け・右クリックメニュー) を登録中...
"%DEST_DIR%\KanoAyuOneDrive.exe" --register-shell

echo.
echo 導入が完了しました！
echo 起動する場合は "%DEST_DIR%\KanoAyuOneDrive.exe" を実行してください。
pause