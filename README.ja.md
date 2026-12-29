<div align="center">

<img src="Assets/lokalbot-icon.svg" width="100" alt="LokalBot のアイコン" />

# LokalBot

**あなた専用のコンテキストエンジン。**

Granola、Wispr Flow、Rewind に代わる、無料でオープンソースのローカルファーストなアプリです。<br />
Claude Code、Codex、そのほかの MCP クライアントからも検索できます。

Bot を参加させずに、すべての通話のメモを残せます。見たことと聞いたことを、まとめて検索できます。<br />
どのアプリでも、自動補完と音声入力が使えます。標準ではローカルで動作します。

<a id="see-it-in-action"></a>

<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/hero/lokalbot-demo-dark.gif" /><img src="Assets/hero/lokalbot-demo-light.gif" width="920" alt="LokalBot を使っている様子。架空のデモデータを使った6つの場面が、それぞれ見出しつきで繰り返し流れる。Bot なしで、すべての通話のメモを：Google Chrome での通話が録音され、リアルタイムの文字起こしが進み、メモが表示される。アクションの引用をクリックすると、文字起こしのその行が開く。見たことと聞いたことを、まとめて検索：「demo pres」と入力すると、画面で見た Keynote の資料と「メール」の返信、それに会議2件が見つかる。会議で決まったことを知っている自動補完：TextEdit で「the Team plan will be $15」の続きに「per seat, billed annually.」が提案され、Tab で受け入れる。必要なことを話すと、カーソルの位置に書く：Option+Space を押し続けると、空の書類にチームへの短い報告が書かれる。自分の仕事について質問して、ソースを確認：ホリデー撮影についての回答が会議を引用し、引用をクリックするとその会議が開く。AI エージェントからも検索できる：ターミナルで Claude Code が LokalBot を呼び出し、デザインレビューで決まったことと、まだ残っていることを一覧にする。" /></picture>

<sub>実際のアプリを、架空のデータで操作しています。待ち時間は省き、入力の一部は早送りしています。</sub>

**macOS、Windows、Linux にインストール**（[Agent Wrapped 2026](https://www.lokalbot.com/wrapped) は、インストールなしで試せます）：

</div>

```bash
# macOS (Apple Silicon, macOS 15+)
brew install --cask stevyhacker/tap/lokalbot

# Windows (10/11 x64, alpha)
winget install LokalBot

# Debian / Ubuntu (x86_64, alpha)
curl -fsSL https://pkg.lokalbot.com/lokalbot.gpg | sudo tee /usr/share/keyrings/lokalbot-archive-keyring.gpg > /dev/null && printf 'Types: deb\nURIs: https://pkg.lokalbot.com/apt\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/lokalbot-archive-keyring.gpg\n' | sudo tee /etc/apt/sources.list.d/lokalbot.sources > /dev/null && sudo apt update && sudo apt install lokalbot

# Fedora (x86_64, alpha)
curl -fsSL https://pkg.lokalbot.com/lokalbot.asc | sudo tee /etc/pki/rpm-gpg/RPM-GPG-KEY-lokalbot > /dev/null && printf '[lokalbot]\nname=LokalBot (alpha)\nbaseurl=https://pkg.lokalbot.com/rpm\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-lokalbot\n' | sudo tee /etc/yum.repos.d/lokalbot.repo > /dev/null && sudo dnf install lokalbot

# Agent Wrapped 2026 (zero install, local coding-agent logs only)
npx lokalbot
```

<div align="center">

[![Download LokalBot for macOS](https://img.shields.io/badge/%E2%80%82Download%20for%20macOS%E2%80%82-Apple%20Silicon-0969da?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for Windows (alpha)](https://img.shields.io/badge/%E2%80%82Download%20for%20Windows%E2%80%82-alpha-0969da?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHZpZXdCb3g9JzAgMCAxNiAxNic%2BPHBhdGggZmlsbD0nd2hpdGUnIGQ9J00wIDBoNy41djcuNUgwek04LjUgMEgxNnY3LjVIOC41ek0wIDguNWg3LjVWMTZIMHpNOC41IDguNUgxNlYxNkg4LjV6Jy8%2BPC9zdmc%2B)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for Linux (alpha)](https://img.shields.io/badge/%E2%80%82Download%20for%20Linux%E2%80%82-alpha-0969da?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Download LokalBot for iPhone and iPad on the App Store](https://img.shields.io/badge/%E2%80%82Download%20on%20the%20App%20Store%E2%80%82-iOS%20%26%20iPadOS-0969da?style=for-the-badge&logo=apple&logoColor=white)](https://apps.apple.com/app/id6836773709)
[![Get the LokalBot companion app for Android on Google Play](https://img.shields.io/badge/%E2%80%82Get%20it%20on%20Google%20Play%E2%80%82-Android-0969da?style=for-the-badge&logo=googleplay&logoColor=white)](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion)

<sub>macOS：<code>.dmg</code> または Homebrew · Windows 10/11 x64：winget、<code>setup.exe</code>、Scoop、ポータブル版の zip（アルファ版） · Linux x86_64：<code>apt</code>/<code>dnf</code>、<code>.deb</code>、<code>.rpm</code>、Arch、<code>.tar.gz</code>（アルファ版） · iOS/iPadOS 18 以降と Android 10 以降のコンパニオンアプリ。<a href="#download">インストールの詳細</a></sub>

**無料のオープンソース（GPLv3） · アカウント不要 · 利用状況の解析もテレメトリもなし · 公証済みの Mac アプリ · 内蔵 AI は、モデルをダウンロードしたあとはオフラインで動作**

[![Latest release](https://img.shields.io/github/v/release/stevyhacker/lokalbot?color=1f6feb&label=release)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/stevyhacker/lokalbot/total?color=1f6feb&label=downloads)](https://github.com/stevyhacker/lokalbot/releases)
[![License: GPLv3](https://img.shields.io/badge/license-GPLv3-2ea043)](LICENSE)
[![MCP: read-only server](https://img.shields.io/badge/MCP-read--only%20server-8250df)](#for-developers--agents)
[![stevyhacker/LokalBot MCP server](https://glama.ai/mcp/servers/stevyhacker/LokalBot/badges/score.svg)](https://glama.ai/mcp/servers/stevyhacker/LokalBot)
[![Raycast Store](https://img.shields.io/badge/Raycast-Store-FF6363?logo=raycast&logoColor=white)](https://www.raycast.com/stevan_bogosavljevic/lokalbot)
[![GitHub Discussions](https://img.shields.io/github/discussions/stevyhacker/lokalbot?color=8250df&label=discussions)](https://github.com/stevyhacker/lokalbot/discussions)

<sub>⭐ LokalBot が役に立ったら、このリポジトリにスターを付けてください。開発しているのは1人で、スターはほかの人が LokalBot を見つける手がかりになります。</sub>

<sub>開発者：<a href="https://stevan.bogosavljevic.me/">Stevan Bogosavljević</a>。応用 AI、ポストトレーニング、評価エンジニアリングのシニア職のお誘いを受け付けています（ヨーロッパの時間帯でのリモート勤務、または転居） · <a href="https://x.com/stevyhacker">X</a> · <a href="https://www.linkedin.com/in/stevan-bogosavljevic/">LinkedIn</a></sub>

[English](README.md) · [简体中文](README.zh-CN.md) · [Türkçe](README.tr.md) · [Deutsch](README.de.md) · **日本語**

[エージェントと CLI](#for-developers--agents) · [機能](#features) · [Windows と Linux](#windows-and-linux) · [iOS と Android](#on-your-phone) · [比較](#how-it-compares) · [パフォーマンス](#performance) · [ベンチマーク](https://www.lokalbot.com/benchmarks) · [ハードウェア計算ツール](https://www.lokalbot.com/hardware) · [コスト計算ツール](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [プライバシー](#privacy) · [はじめ方](#get-started) · [モデル](#local-ai-your-choice) · [Discussions](https://github.com/stevyhacker/lokalbot/discussions) · [ウェブサイト](https://www.lokalbot.com/)

</div>

<a id="for-developers--agents"></a>

## 開発者とエージェント向け

Claude Code、Codex、そのほかの MCP クライアントに、会議のコンテキストを渡せます。何が決まったか、アクションの担当は誰か、ある話題がどこで出たかを質問できます。エージェントは、付属の **`lokalbot-cli`** か、その stdio の **Model Context Protocol（MCP）** サーバーを通して読み取ります。ライブラリを読むことはできますが、変更はできません。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/agents-dark.gif" /><img src="Assets/readme/agents-light.gif" width="720" alt="ターミナルで、今日のデザインレビューでキャッシュについて何が決まり、何がまだ残っているかを Claude Code に質問する。Claude Code は LokalBot を2回呼び出し、決定事項と未完了のアクションを一覧にする" /></picture></div>

**Claude Code プラグイン。** Claude Code の中で実行します：

```
/plugin marketplace add stevyhacker/lokalbot
/plugin install lokalbot@lokalbot
```

引用つきで近況をまとめる `/lokalbot:brief`、自分が言ったこと、見たこと、合意したことを探す `/lokalbot:recall`、LokalBot をインストールして一緒に設定する `/lokalbot:setup` が追加されます。[プラグインのガイド](Distribution/claude-plugin/README.md)をご覧ください。

**または、コマンド1つで接続：**

```bash
# macOS
claude mcp add lokalbot -- /Applications/LokalBot.app/Contents/Helpers/lokalbot-cli mcp
# Windows and Linux, with lokalbot-cli on your PATH
claude mcp add lokalbot -- lokalbot-cli mcp
```

**Codex：** `codex plugin marketplace add stevyhacker/lokalbot --sparse .agents/plugins --sparse Distribution/openai-plugin` を実行し、続けて `codex plugin add lokalbot@lokalbot` を実行します。[ChatGPT と Codex のプラグイン](Distribution/openai-plugin/README.md)をご覧ください。

**Hermes Agent：** [プラグインをインストール](https://www.lokalbot.com/hermes)して `/lokalbot demo` を実行すると、API についての決定の例（架空のデータ）が、タイムスタンプつきで表示されます。`/lokalbot setup` を使うと、会議の検索、要約1件の表示、未完了の約束の確認ができます。[ソースと権限](Distribution/hermes-plugin/README.md)。

アクセスは、標準ではオフです。LokalBot でオンにして、エージェントが読み取れるものを選びます。外部のクライアントは、結果をそれぞれのモデル提供元に送信することがあります。

**会議で出たアクションに、すぐ取りかかる。** どのアクションも、Claude Code か Codex で開けます。タスクとその出どころを書いたプロンプトが入力済みになっているので、内容を確認して送信してください。

CLI は、どのシェルやエージェントからでも使えます：

```bash
lokalbot-cli search "database decision"
lokalbot-cli get latest --include metadata,summary
lokalbot-cli search-files "lease renewal" --kind pdf   # with Files access on
lokalbot-cli search-notes "release steps"              # notes your coding agents saved (with Agent notes access on)
lokalbot-cli mcp
```

<details>
<summary><strong>アクセスをオンにする方法、CLI のインストール、各ツールが返すもの</strong></summary>

Mac では、**設定 → AIエージェント** で **外部エージェントにLokalBotのデータの読み取りを許可** をオンにし、エージェントが読み取れるものにチェックを入れます（会議、画面の記憶、自分について共有した情報、ファイル、エージェントのメモ）。Windows と Linux では、それぞれに別のスイッチがあります。会議ライブラリ、ファイル、エージェントのメモ、画面の記憶は **設定 → AIエージェント**、「自分について共有した情報」は **設定 → あなたについて** にあります。そのあと、**設定 → AIエージェント → エージェントCLI** から CLI をインストールします。

PATH にインストールしていない場合、Mac では `/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli` を使います。Windows と Linux でも、**設定 → AIエージェント → エージェントCLI** からインストールできます。インストール先と PATH への追加方法は、[コーディングエージェント](LinuxWindows/README.md#coding-agents)をご覧ください。コマンドと MCP ツールは、どのプラットフォームでも同じです。

画面の記憶の MCP ツールには、別の許可が必要です。許可の範囲は、今日、過去7日間、保持しているすべての履歴、から選びます。返すのはテキストとメタデータで、復号したスクリーンショットは返しません。`search_files` は、「ファイル」で選んだフォルダを言葉で検索し、ファイルのパス、抜粋、一致した箇所を返します。ファイルへのアクセスの許可が必要で、ファイルを変更することはありません。`search_agent_notes` は、Claude Code と Codex が、それぞれ自分の今後のセッションのために保存したメモを検索します。**コーディングエージェントのメモを読み取る**（**設定 → 画面とアクティビティ**）をオンにし、外部エージェントに「エージェントのメモ」を許可すると使えます。あるエージェントが書き残したことを、別のエージェントが見つけられるようになります。

</details>

アプリには、確認済みのコンテキストを使って作業する、オプションの **エージェントモード** もあります。ファイルとシェルの操作は、エージェントモードの承認設定に従います。読み取り専用の CLI/MCP とは別のものです。

[CLI の使用例](.agents/skills/lokalbot-cli/SKILL.md) · [Claude Code プラグイン](Distribution/claude-plugin/README.md) · [Raycast 拡張機能](https://www.raycast.com/stevan_bogosavljevic/lokalbot) · [Agent Wrapped（`npx lokalbot`）](https://www.lokalbot.com/wrapped) · [MCP の構成](Docs/development/agent-cli.md)

<a id="features"></a>

## 機能

### 会議と記憶

<a id="remember-what-was-agreed"></a>**決まったことを忘れない。** Bot を参加させずに、マイクと会議アプリの音声を録音します。文字起こし、まとめ、決定事項、アクションがローカルで作られ、元の話し合いへの引用が付きます。音声ファイルや動画ファイルを、会議として読み込むこともできます。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/meetings-dark.png" /><img src="Assets/readme/meetings-light.png" width="800" alt="録音した通話のメモ。音声の再生、決まったことのまとめ、アクションが並び、それぞれに発言の時刻が付いている" /></picture></div>

<a id="ask-then-check-the-source"></a>**質問して、ソースを確認。** 自分の仕事について質問できます。回答にはソースの引用が付き、確認できないものがあるときは、そう伝えます。引用から、文字起こしや音声に戻れます。生成されたメモは出発点であり、話し合いそのものの代わりにはなりません。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ask-dark.gif" /><img src="Assets/readme/ask-light.gif" width="720" alt="撮影について何が決まったかを質問すると、番号つきの引用と根拠の一覧が付いた回答が、順に表示される。ソースをクリックすると、ホリデー撮影の計画の会議が開く" /></picture></div>

<table>
  <tr>
    <td width="50%" valign="top"><strong>Maya さんとの間で、残っていることは？</strong><br />
      自分の対応待ちのものと、一緒に決めたことが分かります。話者に一度名前を付けると、そのあとの会議でも LokalBot が声を認識します。</td>
    <td width="50%" valign="top"><strong>このプロジェクトは、いまどうなっている？</strong><br />
      プロジェクトを追跡すると、その名前が出てくる会議、アクション、決定事項を LokalBot が集めます。開くと、現状をまとめた短いメモが、もとになった会議へのリンクつきで表示されます。何を追跡するか迷ったときは、会議に何度も出てくる名前を提案します。</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/people-dark.gif" /><img src="Assets/readme/people-light.gif" width="420" alt="「人物」で Maya さんのページを開いた画面。自分の対応待ちのアクション、提案されたプロジェクト、一緒に決めたことが、会議へのリンクつきで並ぶ" /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/projects-dark.gif" /><img src="Assets/readme/projects-light.gif" width="420" alt="「プロジェクト」が、4件の会議に出てきた Northwind を提案する。追跡するとメモが作られ、ホリデー版の編集の現状が、各会議へのリンクつきで示される" /></picture></td>
  </tr>
</table>

<a id="it-remembers-how-you-work"></a>**あなたの働き方を覚える。** パーソナルコンテキストは、あなたについての事実、好み、目標、信条を集めた、暗号化されたリストです。「質問」に「アジェンダは前日にほしい、と覚えておいて」と伝えるか、設定で項目を追加してください。会議でのあなた自身の発言から、夜間レビューに事実と好みを拾わせることもできます。「質問」はこの内容を使うので、回答があなたの仕事に合ったものになります。

<details>
<summary>パーソナルコンテキストが学習するしくみと、オフにする方法</summary>

- **あなた自身の言葉だけ。** 学習に使うのはあなたの発言で、ほかの話者の発言は決して使いません。発言を読むモデルは、あなたがサーバーを承認しないかぎり、あなたのコンピュータの中にとどまります。
- **出どころが分かる。** 学習したどの項目にも、もとになった行が表示されます。「好み」の項目と、あなたが入力した内容から学習した項目は、残すか破棄するかをあなたが選ぶまで保留になります。会議から拾った事実と目標は、そのまま保存されます。
- **自分でオフにできる。** 学習は標準でオンになっていて、一晩に最大3項目です。設定のスイッチ1つで止まります。
- **エージェントには非公開。** エージェントが読み取るのは、あなたが共有すると選んだ項目だけです。これには別の許可が必要です。

</details>

### どこでも書く、話す

<a id="finish-the-sentence"></a>**文の続きを補完。** ほかのアプリで入力していると、文の続きの候補が灰色の文字で表示されます。**Tab** で次の単語を、**\`** で残りを受け入れます。そのまま入力を続けることもできます。

<div align="center"><img src="Assets/screenshots/autocomplete-memory.gif" alt="John さんとの通話のあと、TextEdit で報告を入力している。「the Harbor beta ships」の続きに「Thursday morning, after the accessibility review.」が提案され、Tab で1単語ずつ受け入れる" width="920" /></div>

<div align="center"><sub>TextEdit での実際の候補を、そのままの速さで。リリース日と条件は、John さんとの会議に出てきたものです。会議は架空のデモです。</sub></div>

- **何に返信しているかが分かる。** 入力欄の上にあるメッセージやページを読むので、やり取りに合った返信になります。
- **許可すれば、会議の内容も覚えている。** 会議と作業の記憶をオンにすると、上のリリース日のように、決まったことを候補に取り入れられます。
- **あなたの言語で書く。** 同じ小型モデルが、ドイツ語、フランス語、イタリア語、スペイン語などにも対応します。
- **コンピュータの中にとどまる。** アプリの中で小型モデルが動きます（Mac、Windows、Linux で Gemma 4 E2B）。入力した内容と、モデルが読むコンテキストは、あなたが自動補完サーバーを選んで承認しないかぎり、あなたのコンピュータの中にとどまります。

<details>
<summary>オンにする方法</summary>

**設定 → 自動補完** でオンにします。先にサンプルの会話で試すことができ、あとから、自動補完がどれだけ書いたかも確認できます。

</details>

<a id="talk-instead-of-typing"></a>**入力する代わりに話す。** ショートカットを押しながら話し、離すと、どのアプリでもカーソルの位置にテキストが入ります。文字起こしはあなたのコンピュータで行われます。最近の音声入力は残るので、もう一度コピーできます。文章作成モードでは、必要なことを話すと、LokalBot がカーソルの位置に文章を書きます。許可すれば、会議の内容も使います。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/dictation-dark.gif" /><img src="Assets/readme/dictation-light.gif" width="720" alt="Option+Space を押しながら、空の書類に音声入力している。小さなパネルが聞き取り、リリース時の価格が入ったチームへの短い報告が、カーソルの位置に表示される" /></picture></div>

<details>
<summary>ショートカットと設定</summary>

**設定 → 音声入力** で音声入力をオンにし、**⌥ Space**（Windows と Linux では **Alt+Space**、またはそこで選んだショートカット）を押しながら話し、離します。Wayland では、デスクトップの設定で `lokalbot dictate` をショートカットに割り当てます。

</details>

<a id="rewrite-what-you-selected"></a>**選択した文章を書き直す。** どのアプリでも、テキストを選択して、文法を直す、短くする、翻訳する、要約する、自分で指示を入力する、のいずれかができます。結果は、選択した部分と置き換えるか、コピーします。**メモリを使って返信を下書き** は会議も検索するので、実際に合意した内容を返信に使えます。使った会議も一覧で表示します。処理には「思考」のモデルを使います。このモデルは、あなたがサーバーを選んで承認した場合を除き、あなたのコンピュータの中にとどまります。

<details>
<summary>ショートカットと設定</summary>

**設定 → 質問**（Windows と Linux では **設定 → 一般**）で選択テキスト操作をオンにし、どのアプリでもテキストを選択して **⌃⇧ W** を押します。Windows と Linux では、⌃⇧ W がタブやウィンドウを閉じる操作なので、ショートカットは **Ctrl+Alt+Space** です。Wayland では、デスクトップの設定で `lokalbot selection-actions` をショートカットに割り当てます。

</details>

<a id="draft-the-follow-up"></a>**フォローアップを下書き。** フォローアップの下書きをローカルで用意し、日次概要と週次作業ログも受け取れます。確認して送るのは、あなた自身です。

### 記憶の検索とタイムライン

<a id="find-something-you-saw"></a>**見たものを探す。** 会議の文字起こしと、オンにした場合は画面で見たものを、まとめて検索できます。キーワードでも意味でも検索でき、アプリの中を探し回らずに、一致した箇所や画面の場面を開けます。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/search-dark.png" /><img src="Assets/readme/search-light.png" width="640" alt="クイック検索で、画面で見た Keynote の資料と「メール」の返信、それにデモのプレゼンテーションに触れている会議2件が見つかる" /></picture></div>

<details>
<summary>ショートカットとアプリのコマンド</summary>

同じウィンドウから、**今すぐ録音** や **音声入力を開始** などのアプリのコマンドも、どのアプリを使っていても実行できます。ショートカットは **⌃⇧ Space**（Windows と Linux では **Ctrl+Shift+Space**）です。使うには、先に **設定 → 質問**（Windows と Linux では **設定 → 一般**）でこのショートカットをオンにしてください。

</details>

<a id="pick-up-where-you-left-off"></a>

<table>
  <tr>
    <td width="50%" valign="top"><strong>まだやることは？</strong><br />
      「今日」には、その日の要約と、未完了のアクションがすべて表示され、それぞれ元の会議にリンクしています。毎朝、夜間レビューが前の日の振り返りを加えます。</td>
    <td width="50%" valign="top"><strong>一日を何に使った？</strong><br />
      一日をセッションごとに振り返れます。記録は、アプリとウィンドウのアクティビティから始まります。画面のテキストとスクリーンショットは、自分でオンにしたときだけ記録します。Claude Code や Codex を使っている場合は、作業をプロジェクト名で示し、関連するプルリクエストとコミットを表示できます。</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/today-dark.gif" /><img src="Assets/readme/today-light.gif" width="420" alt="「今日」に、対応が必要なアクションが、元の会議へのリンクつきで並ぶ。1つを完了にすると残りが表示されたままになり、続いて一日のまとめがスクロールして現れる" /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/timeline-dark.gif" /><img src="Assets/readme/timeline-light.gif" width="420" alt="「タイムライン」に、記録された時間とその日のセッションが表示される。セッションをクリックすると、その根拠と、もとになった書類やウィンドウが開く" /></picture></td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <strong>あれは、どこに保存した？</strong><br />
      選んだフォルダを、中身で検索します。書類、PDF のページ、画像、録音や動画の中の場面が見つかります。<br /><br />
      <picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/files-dark.gif" /><img src="Assets/readme/files-light.gif" width="420" alt="賃貸契約のペットについての条項を検索すると PDF のページが見つかり、睡眠について話しているところを検索すると、ポッドキャストの録音の中の場面が見つかる" /></picture>
    </td>
  </tr>
</table>

### メモ、エージェント、デバイス

**メモを Obsidian や Logseq に保存。** **会議メモのエクスポート** をオンにすると、会議ごとに Markdown のメモが、選んだフォルダ（Obsidian の保管庫や Logseq のグラフなど）に保存されます。オープンソースの [Obsidian 用 LokalBot プラグイン](https://github.com/stevyhacker/obsidian-lokalbot)を使うと、Obsidian の中で、会議の検索、デイリーノートへの未完了のアクションの挿入、LokalBot へのローカルでの質問ができます。Granola、Otter、Fireflies、Fathom、Zoom から移る場合は、データをアップロードしない [Obsidian 用の会議データ変換ツール](https://www.lokalbot.com/migrate)を試すか、LokalBot に直接読み込んでください。[メモをほかの場所に移せますか？](#faq)と [Obsidian での会議の文字起こし](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown)もご覧ください。

**コーディングエージェントに仕事を渡す。** Claude Code、Codex、そのほかの MCP クライアントは、あなたが許可したものを読み取れます。[開発者とエージェント向け](#for-developers--agents)をご覧ください。

<a id="on-your-phone"></a>

#### スマートフォンとタブレットで（iOS と Android）

> [!TIP]
> **LokalBot は、iPhone と iPad 用が [App Store](https://apps.apple.com/app/id6836773709)、Android 用が [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) にあります。** 会議、アクション、一日のまとめを、オフラインで読んだり検索したりできます。コンピュータに質問することも、スマートフォンやタブレットで会議を録音することもできます。同期はコンピュータから直接、エンドツーエンドの暗号化で行われ、間に LokalBot のサーバーは入りません。

iPhone、iPad、Android のアプリは、あなたが共有すると選んだ会議、アクション、タイムライン、一日のまとめ、人物、プロジェクトのコピーを、エンドツーエンドで暗号化して保持します。そのため、オフラインでも読んだり検索したりできます。「質問」はコンピュータに質問を送り、コンピュータが自身の AI 設定で回答します。コンピュータから離れているときは、質問をあとに回せます。ペアリングは、Mac、Windows、Linux のコンピュータの **設定 → スマートフォンとタブレット** で、QR コードを使って行います。同期は、ローカルネットワークか Tailscale を通して、コンピュータから直接行われます。間に LokalBot のサーバーは入りません。ペアリングしたスマートフォンやタブレットで会議を録音し、同じ方法で送ることもできます。コンピュータがそれを処理し、そのあとデバイスは自分のコピーを削除します。

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ios-today-dark.png" /><img src="Assets/readme/ios-today-light.png" width="260" alt="iPhone の LokalBot で「今日」を開いた画面。未完了のアクションと元の会議、昨日の一日のまとめが並ぶ。サンプルライブラリを使用" /></picture>&nbsp;&nbsp;&nbsp;&nbsp;<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/android-today-dark.png" /><img src="Assets/readme/android-today-light.png" width="260" alt="Android の LokalBot で「今日」を開いた画面。未完了のアクションと元の会議、昨日の一日のまとめが並ぶ。サンプルライブラリを使用" /></picture></div>

[App Store でダウンロード](https://apps.apple.com/app/id6836773709)（iOS/iPadOS 18 以降）するか、[Google Play で入手](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion)（Android 10 以降）するか、[最新のリリース](https://github.com/stevyhacker/lokalbot/releases/latest)から Android の APK をインストールします。Google Play 版と、リリースに付いている APK は、署名の鍵が違うので、どちらかを選んでください。あとから切り替えるにはアンインストールが必要で、スマートフォンのコピーとペアリングも消えます。ペアリングの前に、サンプルライブラリを試せます。

<a id="windows-and-linux"></a>

#### Windows と Linux でも（アルファ版）

Rust で書かれた、Windows と Linux 用のネイティブアプリです。同じページがあり、同じライブラリを読むので、ライブラリをコンピュータの間で移せます。質問の履歴、パーソナルコンテキスト、スクリーンショット、記憶した声などの暗号化された項目は、保存したコンピュータでしか開けません。会議、文字起こし、質問、検索、一日の記憶、画面のコンテキスト、音声入力、自動補完、選択テキスト操作、音声の要約（読み上げ）、ファイル、夜間レビュー、パーソナルコンテキスト、カレンダー、エージェントモード、CLI と MCP サーバーは、どれも動作します。アルファ版なので、Windows 版にはまだコード署名がなく、一部の機能は Linux のデスクトップに左右され（Wayland への対応は一部です）、会議の概要での Gmail の利用はまだ移植されていません。[各機能の対応状況](LinuxWindows/README.md#what-works-where)と[スクリーンショット](LinuxWindows/docs/screenshots)をご覧ください。

<sub>動画は、実際の Mac アプリを架空のデータで操作したものです。待ち時間は省き、入力の一部は早送りしています。検索、今日、タイムライン、人物は、あらかじめ用意したライブラリを使っています。メモ、質問への回答、音声入力、自動補完、ファイルの結果は、デバイス上のモデルが出したものです。<a href="Video/lokalbot-landing-demos/README.md">作り方</a>。</sub>

<a id="how-it-compares"></a>

## ほかのアプリとの違い

| いま使っているアプリ | LokalBot の違うところ |
| --- | --- |
| [Granola](https://www.lokalbot.com/lokalbot-vs-granola) | 同じように Bot なしで録音しますが、文字起こしと要約は、標準ではあなたのコンピュータで行います。アカウントもサブスクリプションもありません。 |
| [Apple のメモ](https://www.lokalbot.com/lokalbot-vs-apple-notes) | 「メモ」が録音するのはマイクなので、ヘッドフォンを使っていると、Zoom や Teams の通話で相手の声が入りません。LokalBot は両方の声を録音し、すべての会議を検索できるように残します。メモには、話し合いへの引用が付きます。 |
| [Otter](https://www.lokalbot.com/lokalbot-vs-otter) · [Fireflies](https://www.lokalbot.com/lokalbot-vs-fireflies) · [Fathom](https://www.lokalbot.com/lokalbot-vs-fathom) · [Read.ai](https://www.lokalbot.com/lokalbot-vs-read-ai) | 通話には何も参加せず、音声はあなたのコンピュータにとどまります。録音時間や要約の数の上限もありません。 |
| [Notion AI](https://www.lokalbot.com/lokalbot-vs-notion-ai) | ワークスペースの全員をビジネスプラン（1ユーザーあたり月額 $20）に上げなくても、Bot なしで録音できます。ローカルモデル、Linux への対応、プレーンな Markdown の書き出しもあります。 |
| [Hyprnote（anarlog）](https://www.lokalbot.com/lokalbot-vs-hyprnote) | ローカル AI が内蔵されていて、モデルの実行環境や API キーを別に設定する必要がありません。音声入力、一日のタイムライン、自動補完も、同じアプリに入っています。 |
| [Meetily](https://www.lokalbot.com/lokalbot-vs-meetily) | どちらもオープンソースで、ローカルで動きます。話者分離、会議の検出、MCP アクセスは、LokalBot では Pro 版の機能ではなく、無料です。音声入力、一日のタイムライン、自動補完も、同じアプリに入っています。 |
| [Screenpipe](https://www.lokalbot.com/lokalbot-vs-screenpipe) | LokalBot の記録は、アプリとウィンドウのアクティビティから始まります。画面のテキストとスクリーンショットは、自分でオンにしたときだけ記録し、標準では14日後に削除します。ライセンスは、ソースアベイラブルではなく GPLv3 です。 |
| [Rewind / Limitless](https://www.lokalbot.com/lokalbot-vs-rewind) | Rewind / Limitless の Mac アプリは、Meta による買収のあと、提供が終わりました。LokalBot のタイムラインはオープンソースで、開発が活発に続いています。 |
| [MacWhisper](https://www.lokalbot.com/lokalbot-vs-macwhisper) · [Superwhisper](https://www.lokalbot.com/lokalbot-vs-superwhisper) | 音声入力が、会議メモ、記憶の検索、自動補完と一緒に、無料で使えます。すでにあるファイルの文字起こしには、MacWhisper のほうが向いています。 |
| [Wispr Flow](https://www.lokalbot.com/lokalbot-vs-wispr-flow) | 音声入力と Bot なしの会議メモが、あなたのコンピュータで動きます。アカウントも接続も必要なく、単語数の上限もありません。Wispr Flow は、どちらも自社のクラウドで文字起こしします。 |

<sub>他社の情報は、2026年10月26日に最後に確認しました（Fathom、Notion AI、Read.ai、Rewind / Limitless は2026年11月20日）。詳しい比較と出典は、それぞれのリンク先にあります。商標は、それぞれの所有者に帰属します。</sub>

<a id="performance"></a>

## パフォーマンス

標準のモデルを使い、Apple M4 Max の Mac で計測しました（レポートに記録があるものは、メモリ 48 GB）。速度とメモリの使用量は、お使いのコンピュータ、選んだモデル、コンテキストの長さ、ほかの処理によって変わります。

| 処理 | 計測値 |
| --- | --- |
| 26分の会議のメモとアクション | モデルを読み込み済みで 33.4 秒、コールドスタートで 59.8 秒 |
| 91分の会議のメモとアクション | 約 72 秒 |
| 話者分離 | 実時間の 500 倍の速さ |
| セマンティック検索 | 検索1回につき約 9 ms。検索モデルのサーバーは、待機中に約 0.5 GiB を使用 |
| 自動補完 | キー入力1回につき中央値 56 ms（p95 は 102 ms） |
| 画面のテキスト（Apple Vision） | 合成したスクリーンショット1枚につき約 120 ms、実際のものは平均 243 ms |

標準のモデルは、すべての役割を使う場合、Mac で約 8.8 GB、Windows と Linux で約 4 GB のディスクを使います。これはダウンロードの大きさで、必要な RAM の量ではありません。お使いのコンピュータに収まるかどうか（正確なディスク容量、常駐 RAM、GPU の VRAM）は、[ローカル AI のハードウェア・RAM 計算ツール](https://www.lokalbot.com/hardware)で確認できます。クラウド SaaS と比べた年間の節約額は、[SaaS AI コスト計算ツール](https://www.lokalbot.com/calculator)で見積もれます。軽量プリセットは、自動補完用の LFM2.5 1.2B Instruct（0.73 GB）など、より小さなモデルに切り替えます。すべての表（画面で操作できます）と再現可能な JSON は、[Local Desktop AI Leaderboard](https://www.lokalbot.com/benchmarks)（[JSON](https://www.lokalbot.com/benchmarks.json)）にあり、[Hugging Face の Benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks) にも同じものがあります。計測用のスクリプト（ハーネス）は、[ベンチマークのレポート](Benchmarks/README.md)にあります。

<a id="local-ai-your-choice"></a>

## ローカル AI を自分で選ぶ

内蔵のモデルから始めて、あとから **設定 > モデル** で変更できます。LokalBot は、付属の llama.cpp ランタイム、Ollama、OpenAI 互換サーバーに対応しています。macOS 26 以降の対応する Mac では、Apple Intelligence も使えます。「思考」は、API キーなしで、ご自身の ChatGPT プラン（ChatGPT でサインイン）、Claude プラン（サインイン済みの Claude Code を使用）、Antigravity プラン（サインイン済みの `agy` CLI を使用）、Gemini プラン（サインイン済みの `gemini` CLI を使用）でも動かせます。エージェントモードは、ChatGPT プランで動かせます。リモートのサーバーとプランがコンテキストを受け取るには、先に承認が必要です。

仕事ごとに、違うモデルを使います。Mac の標準は、オープンウェイト（Apache-2.0）で公開している、私たちが微調整した4つのモデル（Hugging Face の `stevyhacker/*-LokalBot-GGUF`）です。すべての役割を使う場合、モデルのファイルは約 8.8 GB です（元のままの公式チェックポイントも、引き続き設定で選べます）。ファイルの大きさはディスクの使用量で、必要な RAM の量ではありません：

| 役割 | 標準のモデル | 形式 | モデルファイルの大きさ（約） |
| --- | --- | --- | ---: |
| 文字起こし | [Qwen3-ASR 1.7B (LokalBot v5)](https://huggingface.co/stevyhacker/Qwen3-ASR-1.7B-LokalBot-GGUF) | GGUF Q8_0 | 2.52 GB |
| 要約とチャット | [Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF) | `Q4_K_M` | 2.74 GB |
| 自動補完 | [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF) | `i1-Q5_K_M` | 3.02 GB |
| セマンティック検索 | EmbeddingGemma 2 | `Q8_0` | 0.31 GB |
| 話者分離 | Nemotron 3（プレビュー版、FluidAudio 経由） | Core ML | 約 0.20 GB |

Mac の小型の文字起こしモデルは、[Qwen3-ASR 0.6B (LokalBot v1)](https://huggingface.co/stevyhacker/Qwen3-ASR-0.6B-LokalBot-GGUF)（`1.02 GB` GGUF Q8_0、Apache-2.0）です。この表には、機能が初めて必要としたときにダウンロードされる補助モデルが入っていません。Qwen3-ASR を使う場合、話者分離で約 1 GB の単語タイミング用モデルが加わります。「ファイル」をオンにすると、画像と音声を扱うための 555 MB のモデル部品（プロジェクター）が加わります。

Qwen3-ASR は、52 の言語と方言に対応しています。文字起こしのほかの選択肢には、Parakeet、Granite Speech、Whisper large-v3 turbo、中国語・日本語・韓国語用の SenseVoice、ロシア語用の GigaAM があります。話者分離には、引き続き Pyannote Community-1 も使えます。軽量プリセットは、自動補完用の LFM2.5 1.2B Instruct（0.73 GB）など、より小さなモデルに切り替えます。選べるモデルは、リリースによって変わることがあります。設定に、いま選ばれているモデルと使えるプリセットが表示されます。速度とメモリの使用量は、お使いのコンピュータ、モデル、コンテキストの長さ、ほかの処理によって変わります。

Windows と Linux では、文字起こしに sherpa-onnx を通して Qwen3-ASR 0.6B を使います（Parakeet v3 と v2、SenseVoice、GigaAM ロシア語、Whisper turbo も選べます）。話者は pyannote segmentation と TitaNet で分離し、自動補完は、Mac と同じく標準で [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF) を使います。要約（[Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF)）と検索（EmbeddingGemma 2）には、Mac と同じモデルを使います。標準のダウンロードは約 4 GB で、llama.cpp は Vulkan 対応の GPU、試験的な CUDA、CPU のいずれかで動きます。

[操作できるリーダーボード](https://www.lokalbot.com/benchmarks) · [ハードウェア・RAM 計算ツール](https://www.lokalbot.com/hardware) · [SaaS コスト計算ツール](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [Hugging Face の Benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks) · [Hugging Face のモデル Collection](https://huggingface.co/collections/stevyhacker/lokalbot-recommended-local-stack) · [プロジェクトのベンチマーク](Benchmarks/README.md) · [モデルカタログ](LokalBot/Engines/ModelCatalog.swift) · [検索の実装](LokalBot/Services/Search/EmbeddingIndex.swift) · [モデルとランタイムの詳細](Docs/development/llm-runtime.md)

<a id="privacy--verify-it"></a>

<a id="privacy"></a>

## プライバシー

**あなたの仕事は、あなた個人のものです。ローカルに置いておくことを、出発点にすべきです。**

録音と内蔵 AI の処理は、あなたのコンピュータで行われます。LokalBot には、アカウントのしくみも、解析サービスも、テレメトリのバックエンドもありません。ライブラリは、あなたのユーザーアカウントの下にある、ローカルのファイルと SQLite に保存されます。

```mermaid
flowchart LR
  subgraph mac [Your computer]
    direction LR
    audio["Mic + meeting-app audio"] --> asr["On-device<br/>transcription"]
    asr --> llm["Local summaries<br/>built-in llama.cpp"]
    screen["Opt-in screen text"] --> db[("Local library<br/>full-text + vector search")]
    asr --> db
    llm --> db
    db --> use["Search · Ask · Today · Timeline"]
    db -.->|read-only, off by default| cli["lokalbot-cli · MCP"]
  end
```

- **何を残すかは、あなたが選びます。** 標準では、アクティビティだけを記録します。画面に表示されているテキストと、暗号化されたスクリーンショットは、自分でオンにしたときだけ記録します。キャプチャの一時停止と、アプリやドメインの除外は、いつでもできます。検出には限界があります。決して残したくないものは、除外してください。
- **いつまで残すかも、あなたが決めます。** キャプチャした画面のテキストとスクリーンショットは、標準では14日後に期限切れになります。この期間は変更できます。場面を自分で保存すると、保存を解除するか削除するまで残ります。
- **ネットワークへのアクセスには、境界があります。** モデル、アップデート、オプションのエージェントのランタイムには、ダウンロードが必要です。アップデートの自動確認は、オフにできます。リモートのモデルサーバーがコンテキストを受け取るのは、あなたがその接続先を承認したあとだけです。オプションのエージェントモードと、外部の CLI/MCP クライアントでは、許可もデータの取り扱いも別になります。
- **スマートフォンがコピーを受け取るのは、ペアリングしたときだけです。** 「設定 → スマートフォンとタブレット」は、標準ではオフです。オンにすると、Mac は、あなたが選んだデータのコピーをエンドツーエンドで暗号化し、あなたがペアリングしたスマートフォンとタブレットに送ります。ローカルネットワークか Tailscale を通り、間に LokalBot のサーバーは入りません。スクリーンショット、画面のテキスト、出席者のメールアドレス、声のプロフィールは、決して共有されません。ペアリングしたスマートフォンで会議を録音し、同じ方法で送ることもできます。Mac がそれを処理し、そのあとスマートフォンは自分のコピーを削除します。

ローカルで処理されていることを確かめるには、モデルをダウンロードし、内蔵のバックエンドを選び、アップデートの自動確認をオフにして、録音、文字起こし、要約の間のネットワーク通信を観察してください。あなたが承認したエージェントのコマンドと、外部のクライアントは、別の経路です。

[プライバシーポリシーの全文を読む](PRIVACY.md) · [セキュリティの問題を非公開で報告する](SECURITY.md)

<a id="download"></a>

<a id="get-started"></a>

## はじめ方

LokalBot は、macOS 15 以降の Apple シリコン搭載 Mac で動きます。Windows 版と Linux 版はアルファ版です。選んだモデルを置く空き容量も必要です。**設定 → モデル** に、ダウンロードの大きさと準備の状況が表示されます。必要なストレージとメモリは、選ぶモデルによって変わります。

| | macOS | Windows（アルファ版） | Linux（アルファ版） |
| --- | --- | --- | --- |
| 動作環境 | Apple シリコン（M1 以降）、macOS 15 以降 | Windows 10 または 11、x64 | x86_64、glibc 2.39 以降（Ubuntu 24.04、Debian 13、Fedora 40 以降）、PulseAudio または PipeWire、Vulkan または OpenGL のドライバー |
| インストール | [`LokalBot-<version>-macos-arm64.dmg`](https://github.com/stevyhacker/lokalbot/releases/latest)：LokalBot を「アプリケーション」にドラッグします。または `brew install --cask stevyhacker/tap/lokalbot`。 | `winget install LokalBot`、または [`LokalBot-<version>-windows-x86_64-setup.exe`](https://github.com/stevyhacker/lokalbot/releases/latest) をダウンロードして、自分のユーザー用にインストールします。スタートメニューのショートカットが作られ、`lokalbot-cli` が `PATH` に入ります。管理者権限は不要です（IT 部門がマシン全体に展開する場合は `/ALLUSERS /VERYSILENT` を指定します）。[Scoop](https://github.com/stevyhacker/scoop-bucket) にもあります：`scoop bucket add lokalbot https://github.com/stevyhacker/scoop-bucket && scoop install lokalbot/lokalbot`。まだコード署名がないので、SmartScreen が先に確認を求めます：**詳細情報 → 実行**。同じリリースに、ポータブル版の zip もあります。 | [`LokalBot-<version>-linux-x86_64.tar.gz`](https://github.com/stevyhacker/lokalbot/releases/latest)：展開して `./install.sh` を実行すると、アプリケーションメニューに LokalBot が追加されます。または、同じリリースの `.deb`（Debian、Ubuntu）、`.rpm`（Fedora、openSUSE）、Arch のパッケージをインストールします。`.deb` と、Fedora での `.rpm` は、LokalBot のリポジトリを追加するので、`sudo apt upgrade` または `sudo dnf upgrade` で新しいバージョンが届きます。Arch のパッケージでは、LokalBot はアップデートをインストールせず、お知らせします。 |
| ライブラリの場所 | `~/Library/Application Support/me.dotenv.LokalBot` | `%LOCALAPPDATA%\LokalBot` | `~/.local/share/LokalBot` |

あるプラットフォームで記録したライブラリは、ほかのプラットフォームでも開けます。Mac の機能には、まだ Windows と Linux にないものがあります。[各機能の対応状況](LinuxWindows/README.md#what-works-where)をご覧ください。

**スマートフォンやタブレットでは：** コンパニオンアプリを [App Store](https://apps.apple.com/app/id6836773709)（iOS/iPadOS 18 以降）か [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion)（Android 10 以降）からダウンロードし、**設定 → スマートフォンとタブレット** でペアリングします。[スマートフォンとタブレットで](#on-your-phone)をご覧ください。

1. **アプリをインストールします。** お使いのプラットフォーム用のアプリを入れて、開きます。
2. **何をキャプチャするかを選びます。** 録音の設定（自動検出、先に確認、手動録音）を確認します。一日の記録は、アクティビティだけで始まります。画面のテキストやスクリーンショットの保存は、別にオンにします。権限は、オンにする機能に必要なものだけを許可してください。
3. **モデルをダウンロードさせます。** そのあとは、内蔵の文字起こし、検索、要約、文章作成がオフラインで動きます。モデルサーバーの設定も、API キーの用意もいりません。

**最初に試すこと：** 短いテスト録音をして、文字起こしをさせてください。それから、自分が言った言葉を検索して、一致した箇所を開きます。画面の記憶や文章作成のツールは、準備ができたら追加してください。

録音する前に会議の参加者に知らせ、同意を得てください。

[リリースノート](https://github.com/stevyhacker/lokalbot/releases) · [設定のヘルプ](SUPPORT.md) · [Homebrew のオプション](Distribution/homebrew/README.md) · [Windows と Linux のガイド](LinuxWindows/README.md)

## FAQ

<details>
<summary><strong>会議に Bot が参加しますか？</strong></summary>

いいえ。LokalBot は、あなたのマイクと会議アプリの音声を、あなたのコンピュータで録音します。Windows と Linux では、できる場合は会議アプリだけを、そうでない場合はコンピュータが再生するすべての音を録音します。音源を分けることと、一人ひとりの話者を識別することは、別のものです。システム音声を取得できないときは、録音がマイクだけになることをアプリが警告します。録音は、必ず参加者の同意を得て行ってください。

</details>

<details>
<summary><strong>画面のすべてを記録しますか？</strong></summary>

いいえ。新しくインストールしたときは、アクティビティだけを記録します。これもオフにできます。画面に表示されているテキストやスクリーンショットの保存には、別の選択と、対応する macOS の権限が必要です（Linux では、デスクトップのアクセシビリティとスクリーンショットへの対応）。除外したアプリとドメイン、保護された入力欄は、スキップします。プライベートブラウズのウィンドウは、そのブラウザかサイトを除外しないかぎり、キャプチャされます。検出した認証情報は伏せ字にし、関連する画素は破棄しますが、検出は完全ではありません。[PRIVACY.md](PRIVACY.md) をご覧ください。

</details>

<details>
<summary><strong>メモをほかの場所に移せますか？</strong></summary>

はい。**会議メモのエクスポート** をオンにすると、会議ごとに Markdown のメモが、選んだフォルダ（Obsidian の保管庫や Logseq のグラフなど）に保存されます。中身は、要約、アクション、関係する人物とプロジェクト、文字起こしです。会議を1件だけ書き出すことも、一日の記憶のメモを書き出すことも、ローカルのルーチンに下書きを保存させることもできます。これらは、暗号化されていない普通のファイルです。同期に使うサービスには、それぞれのプライバシー設定があります。[Obsidian での会議の文字起こし](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown)をご覧ください。

</details>

<details>
<summary><strong>Windows や Linux で動きますか？</strong></summary>

はい、アルファ版として動きます。Windows と Linux のアプリは Rust のネイティブアプリで、ページも、要約と検索のモデルも、ライブラリの形式も同じなので、ライブラリをコンピュータの間で移せます。質問の履歴、パーソナルコンテキスト、スクリーンショット、記憶した声などの暗号化された項目は、保存したコンピュータでしか開けません。会議の概要での Gmail の利用は、いまのところ Mac だけです。Wayland では、一部の機能がデスクトップに左右されます。[各機能の対応状況](LinuxWindows/README.md#what-works-where)をご覧ください。

</details>

<details>
<summary><strong>スマートフォンのアプリはありますか？</strong></summary>

はい。iPhone と iPad 用（iOS/iPadOS 18 以降）は [App Store](https://apps.apple.com/app/id6836773709)、Android 用（Android 10 以降）は [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) にあります。どちらも、コンピュータの LokalBot と一緒に使うコンパニオンアプリです。コンピュータが共有する会議、アクション、一日のまとめを読み、オフラインで検索できます。コンピュータに文字起こしさせる会議を録音し、質問をコンピュータに送ることもできます。共有は、**設定 → スマートフォンとタブレット** をオンにするまでオフです。コピーは、エンドツーエンドで暗号化されて、ローカルネットワークか Tailscale を通ります。LokalBot のサーバーを通ることは、決してありません。

</details>

<a id="contributing--security"></a>

## 貢献する

バグの報告、ドキュメントの改善、コードでの貢献を歓迎します。[問題を報告する](https://github.com/stevyhacker/lokalbot/issues/new/choose)ときは、再現の手順、期待した動作と実際の動作、アプリのバージョン、OS とそのバージョン（Linux では、ディストリビューション、デスクトップ、X11 か Wayland かも）、チップまたは CPU と GPU、RAM、選んだモデルを書いてください。非公開の録音や文字起こしは、報告に入れないでください。

質問、アイデア、共有したい使い方がありますか？ [Discussions](https://github.com/stevyhacker/lokalbot/discussions) でスレッドを始めてください。

大きな変更は、先に [Issue を開いて](https://github.com/stevyhacker/lokalbot/issues)、進め方を相談してください。[CONTRIBUTING.md](CONTRIBUTING.md)、[行動規範](CODE_OF_CONDUCT.md)、[作業の取り決め](AGENTS.md)、[開発ガイド](DEVELOPMENT.md)をご覧ください。プルリクエストは1つの目的に絞り、行った確認を [PR テンプレート](.github/PULL_REQUEST_TEMPLATE.md)に記録してください。目に見える変更には、master と自分のブランチで同じ手順を行った、変更前と変更後の録画を付けてください。録画には、自分の会議やメッセージではなく、サンプルデータを使ってください（[例](https://github.com/stevyhacker/lokalbot/pull/578#issuecomment-7078094930)）。UI テストは、ホストされた CI かリモートのランナーで実行してください。ハードウェアのベンチマーク（M1、M2、M3、Windows、Linux）の提出も歓迎します。[Benchmarks/README.md](Benchmarks/README.md#contribute-hardware-benchmarks) をご覧ください。

<a id="build-from-source"></a>

**ソースからビルド：** 開発ガイドの[ソースからビルド](DEVELOPMENT.md#build-from-source)と[コードの見て回り方](DEVELOPMENT.md#find-your-way-around-the-code)をご覧ください。

## ライセンスと謝辞

LokalBot は、[GPLv3](LICENSE) の自由ソフトウェアです。自動補完エンジンのうち、[Cotabby](https://github.com/FuJacob/cotabby) から移植したコードは、[AGPLv3](LICENSES/AGPL-3.0.txt) のままです。そのほかの第三者のコンポーネントとモデルには、それぞれのライセンスが適用されます。[第三者に関する通知](THIRD_PARTY_NOTICES.md)をご覧ください。

### コード署名ポリシー

無料のコード署名は [SignPath.io](https://signpath.io)、証明書は [SignPath Foundation](https://signpath.org) の提供です。

- **対象：** このリポジトリから GitHub Actions でビルドした、Windows のリリース用の実行ファイル（`lokalbot.exe`、`lokalbot-cli.exe`、`lokalbot-inferd.exe`）と、Inno Setup のインストーラー（`LokalBot-<version>-windows-x86_64-setup.exe`）。上流の第三者のランタイム DLL には、署名し直しません。
- **コミッターとレビュアー：** `stevyhacker/LokalBot` のリポジトリのメンテナー。
- **承認者：** リポジトリの所有者（`@stevyhacker`）。SignPath で、本番用の署名リクエストを手作業で確認し、承認します。
- **プライバシーポリシー：** このプログラムは、利用者、またはこのプログラムをインストールもしくは操作する人が具体的に求めないかぎり、ネットワーク上のほかのシステムにいかなる情報も転送しません。[PRIVACY.md](PRIVACY.md) と [lokalbot.com/privacy](https://www.lokalbot.com/privacy) をご覧ください。

LokalBot は、[llama.cpp](https://github.com/ggml-org/llama.cpp)、[speech-swift](https://github.com/soniqo/speech-swift)、[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)、[WhisperKit](https://github.com/argmaxinc/WhisperKit)、[FluidAudio](https://github.com/FluidInference/FluidAudio)、[Sparkle](https://github.com/sparkle-project/Sparkle)、[XcodeGen](https://github.com/yonaskolb/XcodeGen)、[GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)、[GPUI Kit](https://github.com/longbridge/gpui-kit)、[ONNX Runtime](https://github.com/microsoft/onnxruntime) を使って作られています。使っているモデルには、[Qwen3-ASR](https://huggingface.co/Qwen)、[IBM Granite Speech](https://huggingface.co/ibm-granite)、[Parakeet](https://huggingface.co/nvidia)、[LFM2.5](https://huggingface.co/LiquidAI) などがあります。自動補完エンジンは、[Cotabby](https://cotabby.app) のオープンソースのコードから始まりました。

<sub>英語版の README（2026年12月28日、コミット `3b905e8d`）から翻訳しました。内容が違うときは、[英語版](README.md)が正となります。</sub>
