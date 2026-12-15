@echo off
title KanoAyu OneDrive Client アンインストール・設定リセット
echo ============================================================
echo   KanoAyu OneDrive Client アンインストール・設定リセット
echo ============================================================
echo.
echo [1/4] 起動中の KanoAyuOneDrive.exe を終了しています...
taskkill /IM KanoAyuOneDrive.exe /F >nul 2>&1

echo [2/4] HKCU レジストリ連携（自動起動 / .odstub / 右クリック）を削除中...
reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "KanoAyuOneDrive" /f >nul 2>&1
reg delete "HKCU\Software\Classes\.odstub" /f >nul 2>&1
reg delete "HKCU\Software\Classes\KanoAyu.OneDriveStub" /f >nul 2>&1
reg delete "HKCU\Software\Classes\*\shell\KanoAyuOneDriveDehydrate" /f >nul 2>&1

echo.
echo [3/4] 設定・キャッシュデータ (%APPDATA%\KanoAyuOneDrive) のリセット確認
echo ※ OneDrive 同期フォルダー内のあなたのファイル自体は削除されません。
set "RESET_CFG="
set /p RESET_CFG="設定ファイルとサインイン情報を削除しますか？ (Y/N): "
if /I "%RESET_CFG%"=="Y" goto :do_reset_cfg
echo 設定ファイルは保持しました。
goto :step4

:do_reset_cfg
if exist "%APPDATA%\KanoAyuOneDrive" (
    rmdir /S /Q "%APPDATA%\KanoAyuOneDrive"
    echo 設定フォルダーを削除しました。
) else (
    echo 設定フォルダーは既に存在しませんでした。
)

:step4
echo.
echo [4/4] 本体アンインストーラーの確認...
if exist "%~dp0unins000.exe" goto :run_local_unins
if exist "%ProgramFiles%\KanoAyu OneDrive Client\unins000.exe" goto :run_pf_unins

set "DEL_BIN="
set /p DEL_BIN="スタートメニューショートカットと Program Files の本体を削除しますか？ (Y/N): "
if /I "%DEL_BIN%"=="Y" goto :do_del
goto :done

:run_local_unins
echo Inno Setup アンインストーラーを起動します...
start "" "%~dp0unins000.exe"
goto :done

:run_pf_unins
echo Inno Setup アンインストーラーを起動します...
start "" "%ProgramFiles%\KanoAyu OneDrive Client\unins000.exe"
goto :done

:do_del
if exist "%APPDATA%\Microsoft\Windows\Start Menu\Programs\かのあゆTools\KanoAyu OneDrive Client.lnk" (
    del /F /Q "%APPDATA%\Microsoft\Windows\Start Menu\Programs\かのあゆTools\KanoAyu OneDrive Client.lnk"
)
if exist "%ProgramFiles%\KanoAyu OneDrive Client" (
    rmdir /S /Q "%ProgramFiles%\KanoAyu OneDrive Client"
)
echo 削除処理が完了しました。

:done
echo.
echo 処理が完了しました。何かキーを押すと閉じます。
pause >nul