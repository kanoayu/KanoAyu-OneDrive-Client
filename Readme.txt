======================================================================
  KanoAyu OneDrive Client v1.1.0
  LiberNT / ReactOS / Windows 対応 超軽量 Rust 製 OneDrive クライアント
======================================================================

■ 概要
本家 OneDrive クライアントが動作しない LiberNT (LibreNT) や ReactOS 環境でも
ネイティブに動作するよう、Rust 言語と純粋 Win32 API で開発した超軽量
OneDrive クライアントです。

【v1.1.0 の主なアップデート】
・一般ユーザーが Entra ID を作らなくてもすぐサインインできる「既定パブリック認証」
  および開発者向け配布同梱ファイル「client_id.txt」に対応！
・本家 Windows 10/11 OneDrive 準拠の UI へ刷新
  （右下タスクバーフライアウト、歯車メニュー、セットアップウィザード、左サイドバー設定画面）
・Microsoft Graph `/delta` の親子ID木構造復元＆日本語パス URL デコード対応、
  302 リダイレクトダウンロード修正、リモート親フォルダー自動作成、
  設定変更時のディスク整合性チェック＆「すべて再同期」・`sync.log` 診断ログ追加


■ インストール方法
1. LiberNT (64bit) / Windows 7〜11 の場合：
   同梱の「KanoAyuOneDriveSetup.exe」を実行し、画面の指示に従ってインストール
   してください（64bit/32bit を自動判別して適切なバイナリを導入します）。

2. Classic ReactOS (NT 5.2) 等でインストーラーが OS バージョン警告を出す場合：
   同梱の「install_reactos_legacy.bat」を実行するか、「Portable_x64」または
   「Portable_x86」フォルダー内の KanoAyuOneDrive.exe を任意の場所へコピーして
   起動してください。


■ サインイン方法（一般ユーザーは Entra ID 作成不要！）
【方法A：そのままサインイン（Entra ID 不要・既定）】
1. アプリを起動すると「OneDrive を設定」ウィザードが開きます。
2. 「Microsoft アカウントでサインイン (Entra ID 不要)」をクリックします。
3. ブラウザでサインインして許可を押すと白い画面（nativeclient?code=...）へ遷移します。
4. アドレスバーの URL をコピー（Ctrl+C）するだけでアプリが自動検知してサインイン完了！

【方法B：配布用 client_id.txt を同梱する場合（開発者向け・無料）】
※ 一般ユーザーに Entra ID を作らせる必要はありません。
   開発者が自分の無料 Microsoft アカウントで https://entra.microsoft.com の
   「アプリの登録」（Azure 有料契約・無料試用版・クレカ登録すべて不要で永久無料）
   から 1 つだけ発行したパブリック Client ID を、アプリ設定画面の「詳細設定」→
   「配布用 client_id.txt に書き出し」して KanoAyuOneDrive.exe と同じフォルダーに
   置いて配布すれば、全ユーザーが Entra ID 登録不要で自動ブラウザ認証(PKCE)や
   デバイスコード認証（スマホ・別PC認証）を利用できます！


■ ファイルオンデマンド（.odstub）の使い方
・ファイルオンデマンドモード（既定）では、クラウド上のファイルはローカルフォルダー内に
  「<元のファイル名>.odstub」として表示されます（ディスク消費ほぼゼロ）。
・ダブルクリックすると自動でダウンロードされ、元のアプリで開かれます。
・右クリックメニュー（またはフライアウトの「ファイル オンデマンド」タブ）から：
  - 「常に保持」：実体をダウンロードしてローカル維持
  - 「空き領域を増やす」：クラウドと QuickXorHash 一致を確認のうえ .odstub へ戻す
    （未同期の変更がある場合はデータ保護のため自動で中止します）


■ 問題ファイル保護機能について
・自動除外（絶対にアップロードしません）：
  desktop.ini / Thumbs.db / $RECYCLE.BIN / ~$* / .~lock.* / *.tmp /
  システム属性ファイル など
・アップロード前確認（確認画面が表示されます）：
  .pst / .ost / .sqlite / .mdb / .vhdx / .iso / .one / .lnk / .url /
  .git / node_modules / OneDrive禁止文字・予約名 / 隠しファイル / 大容量ファイル


■ 設定ファイル・診断ログ・アンインストール
・設定・状態・ログ保存先：%APPDATA%\KanoAyuOneDrive\
  (config.json / sync_state.json / auth.dat / sync.log)
・レジストリ登録先：HKCU 配下のみ（詳細は docs\仕様書.md を参照）
・アンインストールおよび設定リセットを行う場合は、同梱の
  「uninstall_and_reset.bat」を実行してください。
  ※ OneDrive 同期フォルダー内のユーザーデータ自体は削除されません。


■ ライセンス
本ソフトウェアのソースコードは MIT License で提供されます。
利用しているオープンソースライブラリおよび YY-Thunks のライセンス表記は
同梱の LICENSE.txt および THIRD_PARTY_NOTICES.txt をご確認ください。
