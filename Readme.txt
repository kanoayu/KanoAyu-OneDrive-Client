======================================================================
  KanoAyu OneDrive Client v1.0.0
  LiberNT / ReactOS / Windows 対応 超軽量 Rust 製 OneDrive クライアント
======================================================================

■ 概要
本家 OneDrive クライアントが動作しない LiberNT (LibreNT) や ReactOS 環境でも
ネイティブに動作するよう、Rust 言語と純粋 Win32 API で一から開発した超軽量
OneDrive クライアントです。

・タスクトレイ常駐（アイコンで同期・警告・一時停止をひと目で確認）
・カーネルドライバ不要の「ファイルオンデマンド」対応（.odstub 方式）
・desktop.ini / Thumbs.db / システム属性ファイルの自動アップロード除外
・OneDrive で問題になりやすいファイル（.pst/.sqlite/.vhdx/.lnk/禁止文字/大容量等）
  を自動保留し、アップロード前に確認メッセージを表示
・モダンブラウザ不要の「デバイスコード認証」対応（スマホや別PCからログイン可能）
・VC++ ランタイムや Win10/11 専用 DLL 不要（Static CRT + YY-Thunks 適用）


■ インストール方法
1. LiberNT (64bit) / Windows 7〜11 の場合：
   同梱の「KanoAyuOneDriveSetup.exe」を実行し、画面の指示に従ってインストール
   してください（64bit/32bit を自動判別して適切なバイナリを導入します）。

2. Classic ReactOS (NT 5.2) 等でインストーラーが OS バージョン警告を出す場合：
   同梱の「install_reactos_legacy.bat」を実行するか、「Portable_x64」または
   「Portable_x86」フォルダー内の KanoAyuOneDrive.exe を任意の場所へコピーして
   起動してください。


■ 初回セットアップ（Microsoft Entra ID 無料 Client ID 登録とサインイン）
本アプリは Microsoft Graph API を直接利用するため、初回のみご自身の
Microsoft Entra ID アプリ（無料）の Client ID を設定画面から入力します。

【手順】
1. 別PCやスマートフォンから Azure ポータルを開きます：
   https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade
2. 「新規登録」をクリックし、以下を設定して登録します：
   ・名前：KanoAyu OneDrive Client（任意）
   ・サポートされるアカウントの種類：
     「任意の組織ディレクトリ内のアカウントと個人の Microsoft アカウント」
   ・リダイレクト URI（モバイルおよびデスクトップ アプリケーション）：
     - http://localhost
     - https://login.microsoftonline.com/common/oauth2/nativeclient
3. 登録後、左メニュー「認証」→「詳細設定」にある
   「パブリック クライアント フローを許可する」を「はい」にして保存します。
4. 「概要」に表示される「アプリケーション (クライアント) ID」をコピーし、
   KanoAyu OneDrive Client の「アカウントと設定」画面の Client ID 欄へ貼り付けます。
5. 「デバイスコード認証 (推奨)」を押すとコードが表示されるので、スマホや別PCから
   https://microsoft.com/devicelogin を開いてコードを入力すればサインイン完了です！
   ※ LiberNT 上に Chrome 等のモダンブラウザがある場合は「ブラウザ認証 (PKCE)」も
      利用できます。


■ ファイルオンデマンド（.odstub）の使い方
・ファイルオンデマンドモード（既定）では、クラウド上のファイルはローカルフォルダー内に
  「<元のファイル名>.odstub」として表示されます（容量ほぼゼロ）。
・ダブルクリックすると自動でダウンロードされ、元のアプリで開かれます。
・右クリックメニュー（またはトレイの「ファイルオンデマンド管理」タブ）から：
  - 「このデバイス上に常に保持する」：実体をダウンロードしてローカル維持
  - 「空き領域を増やす」：クラウドと一致確認のうえ実体を削除し .odstub へ戻す
    （未同期の変更がある場合はデータ保護のため自動で中止します）


■ 問題ファイル保護機能について
・自動除外（絶対にアップロードしません）：
  desktop.ini / Thumbs.db / $RECYCLE.BIN / ~$* / .~lock.* / *.tmp /
  システム属性ファイル など
・アップロード前確認（確認画面が表示されます）：
  .pst / .ost / .sqlite / .mdb / .vhdx / .iso / .one / .lnk / .url /
  .git / node_modules / OneDrive禁止文字・予約名 / 隠しファイル / 大容量ファイル


■ 設定ファイルおよびレジストリ・アンインストールについて
・設定ファイル保存先：%APPDATA%\KanoAyuOneDrive\
  (config.json / sync_state.json / auth.dat)
・レジストリ登録先：HKCU 配下のみ（詳細は docs\仕様書.md を参照）
・アンインストールおよび設定リセットを行う場合は、同梱の
  「uninstall_and_reset.bat」を実行してください。
  ※ OneDrive 同期フォルダー内のユーザーデータ自体は削除されません。


■ ライセンス
本ソフトウェアのソースコードは MIT License で提供されます。
利用しているオープンソースライブラリおよび YY-Thunks のライセンス表記は
同梱の LICENSE.txt および THIRD_PARTY_NOTICES.txt をご確認ください。
