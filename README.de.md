<div align="center">

<img src="Assets/lokalbot-icon.svg" width="100" alt="LokalBot-Symbol" />

# LokalBot

**Dein persönlicher Kontext-Assistent.**

Eine kostenlose, quelloffene Alternative zu Granola, Wispr Flow und Rewind, die standardmäßig lokal arbeitet.<br />
Auch Claude Code, Codex und andere MCP-Clients können sie durchsuchen.

Notizen zu jedem Gespräch, ohne dass ein Bot teilnimmt. Eine Suche für alles, was du gesehen und gehört hast.<br />
Autovervollständigung und Diktat in jeder App. Standardmäßig lokal.

<a id="see-it-in-action"></a>

<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/hero/lokalbot-demo-dark.gif" /><img src="Assets/hero/lokalbot-demo-light.gif" width="920" alt="LokalBot in sechs Szenen mit fiktiven Daten: Eine Besprechung wird aufgenommen und transkribiert, die Suche findet Dokumente und Gespräche, TextEdit vervollständigt einen Satz, ein Diktat erscheint am Cursor, Ask verweist auf eine Quelle und Claude Code ruft Entscheidungen aus einer Designbesprechung ab." /></picture>

<sub>Die echte App mit fiktiven Daten. Wartezeiten wurden gekürzt, manche Tippsequenzen beschleunigt.</sub>

**Für macOS, Windows oder Linux installieren** (oder [Agent Wrapped 2026](https://www.lokalbot.com/wrapped) ohne Installation ausprobieren):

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
[![Downloads](https://img.shields.io/github/downloads/stevyhacker/lokalbot/total?color=1f6feb&label=downloads)](https://github.com/stevyhacker/lokalbot/releases)

<sub>macOS: <code>.dmg</code> oder Homebrew · Windows 10/11 x64: winget, <code>setup.exe</code>, Scoop oder portable ZIP-Datei (Alpha) · Linux x86_64: <code>apt</code>/<code>dnf</code>, <code>.deb</code>, <code>.rpm</code>, Arch oder <code>.tar.gz</code> (Alpha) · Begleit-Apps für iOS/iPadOS 18+ und Android 10+. <a href="#download">Installationsdetails</a></sub>

**Kostenlos und quelloffen (GPLv3) · Kein Konto · Keine Analysen oder Telemetrie · Notarisierte Mac-App · Die eingebaute KI funktioniert nach dem Modelldownload offline**

[![Latest release](https://img.shields.io/github/v/release/stevyhacker/lokalbot?color=1f6feb&label=release)](https://github.com/stevyhacker/lokalbot/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/stevyhacker/lokalbot/total?color=1f6feb&label=downloads)](https://github.com/stevyhacker/lokalbot/releases)
[![License: GPLv3](https://img.shields.io/badge/license-GPLv3-2ea043)](LICENSE)
[![MCP: read-only server](https://img.shields.io/badge/MCP-read--only%20server-8250df)](#for-developers--agents)
[![stevyhacker/LokalBot MCP server](https://glama.ai/mcp/servers/stevyhacker/LokalBot/badges/score.svg)](https://glama.ai/mcp/servers/stevyhacker/LokalBot)
[![Raycast Store](https://img.shields.io/badge/Raycast-Store-FF6363?logo=raycast&logoColor=white)](https://www.raycast.com/stevan_bogosavljevic/lokalbot)
[![GitHub Discussions](https://img.shields.io/github/discussions/stevyhacker/lokalbot?color=8250df&label=discussions)](https://github.com/stevyhacker/lokalbot/discussions)

<sub>⭐ Wenn dir LokalBot hilft, gib dem Repository einen Stern. Das Projekt wird von einer Person entwickelt, und so können andere es leichter finden.</sub>

<sub>Entwickelt von <a href="https://stevan.bogosavljevic.me/">Stevan Bogosavljević</a>. Offen für Senior-Stellen in angewandter KI, Post-Training und Evaluation (remote zu europäischen Arbeitszeiten oder mit Umzug) · <a href="https://x.com/stevyhacker">X</a> · <a href="https://www.linkedin.com/in/stevan-bogosavljevic/">LinkedIn</a></sub>

[English](README.md) · [简体中文](README.zh-CN.md) · [Türkçe](README.tr.md) · **Deutsch** · [日本語](README.ja.md)

[Agenten & CLI](#for-developers--agents) · [Funktionen](#features) · [Windows & Linux](#windows-and-linux) · [iOS & Android](#on-your-phone) · [Vergleich](#how-it-compares) · [Leistung](#performance) · [Benchmarks](https://www.lokalbot.com/benchmarks) · [Hardware-Rechner](https://www.lokalbot.com/hardware) · [Kostenrechner](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [Datenschutz](#privacy) · [Erste Schritte](#get-started) · [Modelle](#local-ai-your-choice) · [Diskussionen](https://github.com/stevyhacker/lokalbot/discussions) · [Website](https://www.lokalbot.com/)

</div>

<a id="for-developers--agents"></a>

## Für Entwickler und Agenten

Gib Claude Code, Codex oder einem anderen MCP-Client den Kontext aus deinen Besprechungen: Was wurde entschieden? Wer ist für eine Aufgabe zuständig? Wo kam ein Thema auf? Agenten lesen über das mitgelieferte **`lokalbot-cli`** oder den stdio-Server für das **Model Context Protocol (MCP)**. Sie können deine Bibliothek lesen, aber nicht ändern.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/agents-dark.gif" /><img src="Assets/readme/agents-light.gif" width="720" alt="Claude Code fragt im Terminal nach Cache-Entscheidungen und offenen Aufgaben und ruft LokalBot dafür zweimal auf." /></picture></div>

**Claude-Code-Plugin.** In Claude Code:

```
/plugin marketplace add stevyhacker/lokalbot
/plugin install lokalbot@lokalbot
```

Das Plugin ergänzt `/lokalbot:brief` für einen Überblick mit Quellen, `/lokalbot:recall` zum Nachschlagen dessen, was du gesagt, gesehen oder vereinbart hast, und `/lokalbot:setup` zur Installation und Einrichtung. Siehe die [Plugin-Anleitung](Distribution/claude-plugin/README.md).

**Oder mit einem Befehl verbinden:**

```bash
# macOS
claude mcp add lokalbot -- /Applications/LokalBot.app/Contents/Helpers/lokalbot-cli mcp
# Windows and Linux, with lokalbot-cli on your PATH
claude mcp add lokalbot -- lokalbot-cli mcp
```

**Codex:** `codex plugin marketplace add stevyhacker/lokalbot --sparse .agents/plugins --sparse Distribution/openai-plugin`, dann `codex plugin add lokalbot@lokalbot`. Siehe das [Plugin für ChatGPT und Codex](Distribution/openai-plugin/README.md).

Der Zugriff ist standardmäßig deaktiviert. Du aktivierst ihn in LokalBot und legst fest, was Agenten lesen dürfen. Externe Clients können Ergebnisse an ihre eigenen Modellanbieter übermitteln.

**Eine Aufgabe aus einer Besprechung angehen?** Öffne sie in Claude Code oder Codex. Die Eingabe mit Aufgabe und Herkunft ist schon vorbereitet; du prüfst und sendest sie selbst.

Die CLI lässt sich auch aus einer beliebigen Shell oder einem Agenten aufrufen:

```bash
lokalbot-cli search "database decision"
lokalbot-cli get latest --include metadata,summary
lokalbot-cli search-files "lease renewal" --kind pdf   # with Files access on
lokalbot-cli search-notes "release steps"              # notes your coding agents saved (with Agent notes access on)
lokalbot-cli mcp
```

<details>
<summary><strong>Zugriff aktivieren, CLI installieren und Ergebnisse der Werkzeuge verstehen</strong></summary>

Aktiviere am Mac **Allow external agents to read your LokalBot data** unter **Settings → AI agents**. Wähle aus, was Agenten lesen dürfen: Meetings, Screen memory, What I shared about myself, Files oder Agent notes. Unter Windows und Linux findest du die Schalter für die Meetingbibliothek, Dateien, Agentennotizen und das Bildschirmgedächtnis unter **Settings → AI agents**. Den Zugriff auf **What I shared about myself** erlaubst du unter **Settings → About you**. Installiere die CLI auf allen drei Plattformen unter **Settings → AI agents → Agent CLI**.

Ohne Installation im `PATH` nutze am Mac `/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli`. Wo die CLI unter Windows und Linux installiert wird und wie du sie zum `PATH` hinzufügst, steht unter [Coding agents](LinuxWindows/README.md#coding-agents). Die Befehle und MCP-Werkzeuge sind auf allen Plattformen gleich.

Die MCP-Werkzeuge für das Bildschirmgedächtnis benötigen eine eigene Freigabe für heute, die letzten sieben Tage oder den gesamten gespeicherten Verlauf. Sie liefern Text und Metadaten, keine entschlüsselten Bildschirmfotos. `search_files` durchsucht die unter Files ausgewählten Ordner anhand ihres Inhalts und liefert Pfade, Auszüge und Fundstellen. Es benötigt Files-Zugriff und verändert keine Dateien. `search_agent_notes` durchsucht Notizen, die Claude Code und Codex für spätere Sitzungen gespeichert haben. Aktiviere dafür **Read coding agent notes** unter **Settings → Screen & activity** und erlaube externen Agenten unter **Settings → AI agents** den Zugriff auf **Agent notes**.

</details>

Für die Arbeit mit geprüftem Kontext gibt es einen optionalen **Agent Mode**. Datei- und Shell-Aktionen richten sich nach dessen Freigabeeinstellungen. Dieser Modus ist von der schreibgeschützten CLI/MCP-Schnittstelle getrennt.

[CLI-Beispiele](.agents/skills/lokalbot-cli/SKILL.md) · [Claude-Code-Plugin](Distribution/claude-plugin/README.md) · [Raycast-Erweiterung](https://www.raycast.com/stevan_bogosavljevic/lokalbot) · [Agent Wrapped (`npx lokalbot`)](https://www.lokalbot.com/wrapped) · [MCP-Architektur](Docs/development/agent-cli.md)

<a id="features"></a>

## Funktionen

### Besprechungen und Gedächtnis

<a id="remember-what-was-agreed"></a>**Halte fest, was vereinbart wurde.** Nimm den Ton von Mikrofon und Meeting-App auf, ohne dass ein Bot beitritt. LokalBot erstellt lokale Transkripte, Zusammenfassungen, Entscheidungen und Aufgaben mit Verweisen auf die jeweilige Gesprächsstelle. Audio- und Videodateien lassen sich auch als Besprechungen importieren.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/meetings-dark.png" /><img src="Assets/readme/meetings-light.png" width="800" alt="Notizen zu einer Aufnahme mit Wiedergabe, Zusammenfassung, Aufgaben und Zeitmarken." /></picture></div>

<a id="ask-then-check-the-source"></a>**Frag nach und prüfe die Quelle.** Stelle Fragen zu deiner Arbeit. Antworten nennen ihre Quellen und weisen darauf hin, wenn sich eine Aussage nicht belegen lässt. Ein Verweis führt zum Transkript oder Audio. Automatisch erstellte Notizen sind ein Ausgangspunkt und kein Ersatz für das Gespräch.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ask-dark.gif" /><img src="Assets/readme/ask-light.gif" width="720" alt="Eine Antwort zur Drehplanung erscheint mit nummerierten Quellen. Ein Klick öffnet das zugehörige Planungsgespräch." /></picture></div>

<table>
  <tr>
    <td width="50%" valign="top"><strong>Was ist mit Maya noch offen?</strong><br />Sieh, was auf dich wartet und was ihr gemeinsam entschieden habt. Benennst du eine Person einmal, erkennt LokalBot ihre Stimme in späteren Besprechungen.</td>
    <td width="50%" valign="top"><strong>Wo steht dieses Projekt?</strong><br />Verfolge ein Projekt, um Besprechungen, Aufgaben und Entscheidungen zu sammeln, in denen es vorkommt. Dort findest du einen kurzen Status mit Links zu den Gesprächen. LokalBot schlägt auch Namen vor, die in deinen Besprechungen öfter fallen.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/people-dark.gif" /><img src="Assets/readme/people-light.gif" width="420" alt="Mayas Seite zeigt eine offene Aufgabe, ein vorgeschlagenes Projekt und frühere gemeinsame Entscheidungen mit Gesprächslinks." /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/projects-dark.gif" /><img src="Assets/readme/projects-light.gif" width="420" alt="Die Projektseite schlägt Northwind nach vier Besprechungen vor und zeigt eine verlinkte Statusnotiz." /></picture></td>
  </tr>
</table>

<a id="it-remembers-how-you-work"></a>**Merkt sich, wie du arbeitest.** Personal Context ist eine verschlüsselte Liste deiner Fakten, Vorlieben, Ziele und Grundsätze. Sag Ask etwa „Merk dir, dass ich die Tagesordnung am Vortag haben möchte“, ergänze Einträge in den Einstellungen oder lass die nächtliche Auswertung Fakten und Vorlieben aus deinen eigenen Worten in Besprechungen ableiten. Ask kann diesen Kontext für passendere Antworten verwenden.

<details>
<summary>Wie Personal Context lernt und wie du es abschaltest</summary>

- **Nur deine eigenen Worte.** Das Modell lernt aus deinen Gesprächsbeiträgen, nicht aus denen anderer. Es bleibt auf deinem Rechner, außer du gibst einen Server frei.
- **Mit nachvollziehbarer Herkunft.** Jeder gelernte Eintrag verweist auf seine Gesprächsstelle. Vorlieben und alles, was aus getipptem Text stammt, kannst du bestätigen oder verwerfen. Fakten und Ziele aus Besprechungen werden direkt gespeichert.
- **Jederzeit abschaltbar.** Standardmäßig sind bis zu drei Einträge pro Nacht möglich. Ein Schalter in den Einstellungen deaktiviert das Lernen.
- **Getrennte Agentenfreigabe.** Agenten lesen nur die Einträge, die du separat für sie freigibst.

</details>

### Überall schreiben und diktieren

<a id="finish-the-sentence"></a>**Vervollständige deine Sätze.** In anderen Apps erscheint die vorgeschlagene Fortsetzung in grauer Schrift. Mit **Tab** übernimmst du das nächste Wort, mit **\`** den Rest, oder du tippst einfach weiter.

<div align="center"><img src="Assets/screenshots/autocomplete-memory.gif" alt="Beim Schreiben in TextEdit schlägt LokalBot nach einer fiktiven Besprechung einen Veröffentlichungstermin vor. Tab übernimmt jeweils ein Wort." width="920" /></div>

<div align="center"><sub>Live-Vorschläge in TextEdit. Datum und Bedingung für die Veröffentlichung stammen aus der fiktiven Besprechung mit John.</sub></div>

- **Bezieht sich auf den richtigen Text.** LokalBot liest die Nachricht oder Seite über dem Eingabefeld, damit die Antwort zum Gespräch passt.
- **Berücksichtigt deine Besprechungen, wenn du es erlaubst.** Mit aktiviertem Besprechungs- und Arbeitsgedächtnis kann es Vereinbarungen wie den Veröffentlichungstermin berücksichtigen.
- **Schreibt in deiner Sprache.** Das gleiche kleine Modell unterstützt unter anderem Deutsch, Französisch, Italienisch und Spanisch.
- **Bleibt auf deinem Rechner.** Das kleine Modell Gemma 4 E2B läuft in der App auf Mac, Windows und Linux. Eingaben und gelesener Kontext bleiben auf deinem Rechner, außer du wählst und genehmigst einen Server für die Autovervollständigung.

<details>
<summary>So schaltest du die Funktion ein</summary>

Aktiviere sie unter **Settings → Autocomplete**. Dort kannst du sie an einem Beispielgespräch testen und später sehen, wie viel Text sie für dich geschrieben hat.

</details>

<a id="talk-instead-of-typing"></a>**Sprich, statt zu tippen.** Halte die Tastenkombination, sprich und lass sie los, um in einer beliebigen App Text am Cursor einzufügen. Die Transkription läuft auf deinem Rechner. Letzte Diktate bleiben zum erneuten Kopieren verfügbar. Im Compose-Modus beschreibst du, was du brauchst, und LokalBot schreibt es am Cursor. Mit deiner Freigabe kann es Besprechungen einbeziehen.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/dictation-dark.gif" /><img src="Assets/readme/dictation-light.gif" width="720" alt="Nach dem Diktat per Option-Leertaste erscheint eine kurze Nachricht am Cursor." /></picture></div>

<details>
<summary>Tastenkürzel und Einstellungen</summary>

Aktiviere Diktat unter **Settings → Dictation**. Halte **⌥ Leertaste** (**Alt+Leertaste** unter Windows und Linux oder ein dort gewähltes Kürzel), sprich und lass los. Unter Wayland lege `lokalbot dictate` in den Einstellungen deiner Desktopumgebung auf ein Tastenkürzel.

</details>

<a id="rewrite-what-you-selected"></a>**Überarbeite markierten Text.** Markiere Text in einer App, um Grammatik zu korrigieren, ihn zu kürzen, zu übersetzen oder zusammenzufassen oder eine eigene Anweisung zu geben. Ersetze die Auswahl oder kopiere das Ergebnis. **Draft a reply with my memory** durchsucht zusätzlich Besprechungen und listet die verwendeten Gespräche auf. Das Think-Modell läuft auf deinem Rechner, außer du wählst einen Server und genehmigst ihn.

<details>
<summary>Tastenkürzel und Einstellungen</summary>

Aktiviere Auswahlaktionen unter **Settings → Ask** (unter Windows und Linux **Settings → General**). Markiere Text in einer App und drücke **⌃⇧ W**. Unter Windows und Linux gilt **Ctrl+Alt+Leertaste**, weil **⌃⇧ W** dort Tabs und Fenster schließt. Unter Wayland kannst du `lokalbot selection-actions` in den Einstellungen deiner Desktopumgebung einem Kürzel zuweisen.

</details>

<a id="draft-the-follow-up"></a>**Bereite die Nachbereitung vor.** Erstelle lokale Entwürfe für Folgemeldungen und erhalte Tagesübersichten und Wochenprotokolle. Prüfen und senden übernimmst du selbst.

### Suche und Zeitleiste

<a id="find-something-you-saw"></a>**Finde wieder, was du gesehen hast.** Eine Suche für Besprechungstranskripte und, wenn aktiviert, Bildschirminhalte. Suche nach Stichwörtern oder nach Bedeutung und springe direkt zur passenden Gesprächsstelle oder zum Bildschirmmoment.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/search-dark.png" /><img src="Assets/readme/search-light.png" width="640" alt="Die Schnellsuche findet eine Keynote-Präsentation, eine Mail-Antwort und zwei Besprechungen." /></picture></div>

<details>
<summary>Tastenkürzel und App-Befehle</summary>

Im selben Fenster kannst du aus jeder App Befehle wie **Record now** oder **Start dictation** ausführen. Das Kürzel ist **⌃⇧ Leertaste** bzw. **Ctrl+Shift+Leertaste** unter Windows und Linux. Aktiviere es unter **Settings → Ask**, unter Windows und Linux unter **Settings → General**.

</details>

<a id="pick-up-where-you-left-off"></a>

<table>
  <tr>
    <td width="50%" valign="top"><strong>Was muss ich noch erledigen?</strong><br />Today zeigt die Tagesübersicht und offene Aufgaben, jeweils mit Link zur Besprechung. Morgens ergänzt die nächtliche Auswertung einen Rückblick auf den Vortag.</td>
    <td width="50%" valign="top"><strong>Womit habe ich den Tag verbracht?</strong><br />Gehe den Tag Sitzung für Sitzung durch. Die Erfassung beginnt mit App- und Fensteraktivität. Bildschirmtext und Bildschirmfotos sind gesondert zu aktivieren. Bei Claude Code oder Codex können Projektnamen sowie zugehörige Pull Requests und Commits angezeigt werden.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/today-dark.gif" /><img src="Assets/readme/today-light.gif" width="420" alt="Today zeigt verlinkte Aufgaben. Nach dem Abhaken einer Aufgabe erscheint der Tagesrückblick." /></picture></td>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/timeline-dark.gif" /><img src="Assets/readme/timeline-light.gif" width="420" alt="Die Zeitleiste zeigt erfasste Stunden und Sitzungen mit den zugehörigen Dokumenten und Fenstern." /></picture></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><strong>Wo ist die Datei?</strong><br />Durchsuche selbst ausgewählte Ordner anhand des Inhalts: Dokumente, PDF-Seiten, Bilder und Stellen in Audio- und Videoaufnahmen.<br /><br />
      <picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/files-dark.gif" /><img src="Assets/readme/files-light.gif" width="420" alt="Die Dateisuche findet eine Klausel in einem PDF und eine passende Stelle in einer Podcast-Aufnahme." /></picture>
    </td>
  </tr>
</table>

### Deine Notizen, Agenten und Geräte

**Behalte deine Notizen in Obsidian oder Logseq.** Aktiviere **Meeting note export**, um für jede Besprechung eine Markdown-Datei in einem Ordner deiner Wahl abzulegen, etwa in einem Obsidian-Vault oder Logseq-Graphen. Das quelloffene [LokalBot-Plugin für Obsidian](https://github.com/stevyhacker/obsidian-lokalbot) durchsucht Besprechungen, fügt offene Aufgaben in Daily Notes ein und lässt dich LokalBot direkt in Obsidian befragen. Du wechselst von Granola, Otter, Fireflies, Fathom oder Zoom? Nutze den [Konverter für Besprechungsexporte nach Obsidian](https://www.lokalbot.com/migrate) ohne Upload, oder importiere direkt in LokalBot. Siehe [Kann ich meine Notizen mitnehmen?](#faq) und [Besprechungstranskripte in Obsidian](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown).

**Gib deine Arbeit an Coding-Agenten weiter.** Claude Code, Codex und andere MCP-Clients können nur lesen, was du freigibst. Siehe [Für Entwickler und Agenten](#for-developers--agents).

<a id="on-your-phone"></a>

#### Auf dem Smartphone und Tablet (iOS und Android)

> [!TIP]
> **LokalBot gibt es im [App Store](https://apps.apple.com/app/id6836773709) für iPhone und iPad sowie auf [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) für Android.** Lies und durchsuche Besprechungen, Aufgaben und Tagesrückblicke offline, stelle deinem Rechner Fragen und zeichne Besprechungen auf. Die Synchronisierung läuft direkt mit deinem Rechner, Ende-zu-Ende-verschlüsselt und ohne LokalBot-Server.

Die Apps für iPhone, iPad und Android halten eine Ende-zu-Ende-verschlüsselte Kopie der Besprechungen, Aufgaben, Zeitleiste, Tagesrückblicke, Personen und Projekte, die du freigibst. Ask leitet Fragen an deinen Rechner weiter, der mit seinen eigenen KI-Einstellungen antwortet. Ohne Verbindung kannst du eine Frage für später vormerken. Kopple die Geräte per QR-Code unter **Settings → Phones & tablets** auf einem Mac, Windows- oder Linux-Rechner. Sie synchronisieren direkt über dein lokales Netz oder Tailscale, ohne LokalBot-Server. Ein gekoppeltes Gerät kann außerdem eine Besprechung aufnehmen und auf demselben Weg senden. Der Rechner verarbeitet sie, anschließend löscht das Mobilgerät seine Kopie.

<div align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/ios-today-dark.png" /><img src="Assets/readme/ios-today-light.png" width="260" alt="Today auf dem iPhone: offene Aufgaben, verlinkte Besprechungen und der Rückblick auf gestern in einer Beispielbibliothek." /></picture>&nbsp;&nbsp;&nbsp;&nbsp;<picture><source media="(prefers-color-scheme: dark)" srcset="Assets/readme/android-today-dark.png" /><img src="Assets/readme/android-today-light.png" width="260" alt="Today auf Android: offene Aufgaben, verlinkte Besprechungen und der Rückblick auf gestern in einer Beispielbibliothek." /></picture></div>

[Im App Store laden](https://apps.apple.com/app/id6836773709) (iOS und iPadOS ab Version 18), [bei Google Play laden](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) (Android ab Version 10) oder das Android-APK aus dem [aktuellen Release](https://github.com/stevyhacker/lokalbot/releases/latest) installieren. Google Play und Release-APKs sind unterschiedlich signiert. Beim späteren Wechsel musst du die App deinstallieren; dadurch werden die Kopie auf dem Gerät und die Kopplung entfernt. Die Beispielbibliothek lässt sich vor dem Koppeln ausprobieren.

<a id="windows-and-linux"></a>

#### Auch unter Windows und Linux (Alpha)

Die native Rust-App für Windows und Linux hat die gleichen Seiten und liest das gleiche Bibliotheksformat. Dadurch lässt sich eine Bibliothek auf einen anderen Rechner mitnehmen. Verschlüsselte Einträge, etwa der Ask-Verlauf, Personal Context, Bildschirmfotos und gespeicherte Stimmen, lassen sich nur auf dem Rechner öffnen, der sie gespeichert hat. Unterstützt werden Besprechungen, Transkription, Ask, Suche, Tagesgedächtnis, Bildschirmkontext, Diktat, Autovervollständigung, Auswahlaktionen, gesprochene Zusammenfassungen, Files, nächtliche Auswertung, Personal Context, Kalender, Agent Mode, CLI und MCP-Server. Die Windows-Version ist noch nicht signiert. Unter Linux hängen einige Funktionen von der Desktopumgebung ab (Wayland wird teilweise unterstützt). Gmail ist in Besprechungsübersichten noch nicht verfügbar. Siehe [Funktionsübersicht](LinuxWindows/README.md#what-works-where) und [Bildschirmfotos](LinuxWindows/docs/screenshots).

<sub>Die Aufnahmen zeigen die echte Mac-App mit fiktiven Daten. Wartezeiten wurden gekürzt, manche Tippsequenzen beschleunigt. Suche, Today, Zeitleiste und Personen greifen auf eine vorbereitete Bibliothek zu. Notizen, Ask-Antworten, Diktat, Autovervollständigung und Files-Ergebnisse stammen von lokalen Modellen. <a href="Video/lokalbot-landing-demos/README.md">So wurden die Aufnahmen erstellt</a>.</sub>

<a id="how-it-compares"></a>

## Vergleich mit anderen Anwendungen

| Du kommst von … | Was LokalBot anders macht |
| --- | --- |
| [Granola](https://www.lokalbot.com/lokalbot-vs-granola) | Aufnahme ohne Bot, aber Transkription und Zusammenfassungen laufen standardmäßig auf deinem Rechner. Kein Konto und kein Abo. |
| [Apple Notes](https://www.lokalbot.com/lokalbot-vs-apple-notes) | Notes nimmt das Mikrofon auf. Mit Kopfhörern fehlt daher die Gegenseite eines Zoom- oder Teams-Anrufs. LokalBot zeichnet beide Seiten auf und macht Besprechungen durchsuchbar, mit Notizen, die auf das Gespräch verweisen. |
| [Otter](https://www.lokalbot.com/lokalbot-vs-otter) · [Fireflies](https://www.lokalbot.com/lokalbot-vs-fireflies) · [Fathom](https://www.lokalbot.com/lokalbot-vs-fathom) · [Read.ai](https://www.lokalbot.com/lokalbot-vs-read-ai) | Es tritt kein Bot bei, Audio bleibt auf deinem Rechner und es gibt keine Obergrenze für Minuten oder Zusammenfassungen. |
| [Notion AI](https://www.lokalbot.com/lokalbot-vs-notion-ai) | Bot-freie Aufnahme ohne Business-Upgrade aller Arbeitsbereichslizenzen (20 US-Dollar pro Person und Monat), mit lokalen Modellen, Linux-Unterstützung und Markdown-Export. |
| [Hyprnote (anarlog)](https://www.lokalbot.com/lokalbot-vs-hyprnote) | Die lokale KI ist eingebaut. Kein separater Modelldienst und keine API-Schlüssel nötig. Diktat, Zeitleiste und Autovervollständigung sind in derselben App. |
| [Meetily](https://www.lokalbot.com/lokalbot-vs-meetily) | Beide sind quelloffen und laufen lokal. Sprechertrennung, Besprechungserkennung und MCP-Zugriff sind hier kostenlos statt Teil einer Pro-Version. Diktat, Zeitleiste und Autovervollständigung sind integriert. |
| [Screenpipe](https://www.lokalbot.com/lokalbot-vs-screenpipe) | Beginnt mit App- und Fensteraktivität. Bildschirmtext und Bildschirmfotos werden erst nach Aktivierung erfasst und standardmäßig nach 14 Tagen gelöscht. GPLv3 statt nur einsehbarem Quellcode. |
| [Rewind / Limitless](https://www.lokalbot.com/lokalbot-vs-rewind) | Die Mac-App von Rewind / Limitless wurde nach der Übernahme durch Meta eingestellt. LokalBots Zeitleiste ist quelloffen und wird aktiv entwickelt. |
| [MacWhisper](https://www.lokalbot.com/lokalbot-vs-macwhisper) · [Superwhisper](https://www.lokalbot.com/lokalbot-vs-superwhisper) | Diktat, Besprechungsnotizen, Suche und Autovervollständigung gibt es zusammen und kostenlos. Für das Transkribieren vorhandener Dateien eignet sich MacWhisper besser. |
| [Wispr Flow](https://www.lokalbot.com/lokalbot-vs-wispr-flow) | Diktat und bot-freie Besprechungsnotizen laufen auf deinem Rechner, ohne Konto, Wortlimit oder Internetverbindung. Wispr Flow transkribiert beides in seiner Cloud. |

<sub>Die Angaben zu den Vergleichsprodukten wurden laut englischer Vorlage zuletzt am 26. Oktober 2026 geprüft, für Fathom, Notion AI, Read.ai und Rewind / Limitless am 20. November 2026. Die verlinkten Vergleiche enthalten Quellen. Marken gehören ihren jeweiligen Inhabern.</sub>

<a id="performance"></a>

## Leistung

Gemessen auf Macs mit Apple M4 Max (48 GB Arbeitsspeicher, sofern im Bericht angegeben) und den Standardmodellen. Geschwindigkeit und Speicherbedarf hängen von Rechner, Modellwahl, Kontextlänge und anderen laufenden Anwendungen ab.

| Aufgabe | Messergebnis |
| --- | --- |
| Notizen und Aufgaben für 26 Minuten Besprechung | 33,4 s mit geladenem Modell, 59,8 s beim Kaltstart |
| Notizen und Aufgaben für 91 Minuten Besprechung | rund 72 s |
| Sprechertrennung | 500-fache Echtzeit |
| Semantische Suche | rund 9 ms pro Anfrage; der Modellserver benötigt im Leerlauf etwa 0,5 GiB |
| Autovervollständigung | Median 56 ms pro Tastendruck (102 ms beim 95. Perzentil) |
| Bildschirmtext (Apple Vision) | rund 120 ms pro synthetischem Bildschirmfoto, durchschnittlich 243 ms bei echten Aufnahmen |

Wenn alle Rollen genutzt werden, benötigen die Standardmodelle auf einem Mac etwa 8,8 GB Speicherplatz, unter Windows und Linux etwa 4 GB. Das sind Downloadgrößen, keine RAM-Anforderungen. Der [Hardware- und RAM-Rechner](https://www.lokalbot.com/hardware) schätzt Speicherplatz, Arbeitsspeicher und Grafikspeicher für deinen Rechner. Der [SaaS-Kostenrechner](https://www.lokalbot.com/calculator) schätzt mögliche jährliche Einsparungen. Die Einstellung Lightweight nutzt kleinere Modelle, darunter LFM2.5 1.2B Instruct (0,73 GB) für die Autovervollständigung. Interaktive Tabellen und reproduzierbare JSON-Daten stehen in der [Rangliste für lokale Desktop-KI](https://www.lokalbot.com/benchmarks) ([JSON](https://www.lokalbot.com/benchmarks.json)) sowie im [Hugging Face Benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks). Messwerkzeuge und Rohdaten sind in den [Benchmark-Berichten](Benchmarks/README.md) dokumentiert.

<a id="local-ai-your-choice"></a>

## Lokale KI: Du wählst die Modelle

Starte mit den eingebauten Modellen und ändere sie bei Bedarf unter **Settings > Models**. Neben der mitgelieferten llama.cpp-Laufzeit unterstützt LokalBot Ollama, OpenAI-kompatible Server und Apple Intelligence auf unterstützten Macs ab macOS 26. Think kann ohne API-Schlüssel auch dein ChatGPT-Abo (Sign in with ChatGPT), Claude-Abo (über dein angemeldetes Claude Code), Antigravity-Abo (über deine angemeldete `agy`-CLI) oder Gemini-Abo (über deine angemeldete `gemini`-CLI) nutzen. Agent Mode kann ebenfalls über das ChatGPT-Abo laufen. Externe Server und Abos erhalten Kontext erst nach deiner Freigabe.

Für unterschiedliche Aufgaben kommen verschiedene Modelle zum Einsatz. Die Mac-Standardeinstellungen nutzen vier eigene Fine-Tunes mit offenen Gewichten unter Apache-2.0 (`stevyhacker/*-LokalBot-GGUF` auf Hugging Face). Wenn alle Rollen genutzt werden, belegen die Modelle etwa 8,8 GB auf dem Datenträger. Die ursprünglichen Modelle bleiben in den Einstellungen auswählbar. Die Dateigrößen sind keine RAM-Anforderungen:

| Aufgabe | Standardmodell | Format | Ungefähre Dateigröße |
| --- | --- | --- | ---: |
| Transkription | [Qwen3-ASR 1.7B (LokalBot v3)](https://huggingface.co/stevyhacker/Qwen3-ASR-1.7B-LokalBot-GGUF) | GGUF Q8_0 | 2,52 GB |
| Zusammenfassungen und Chat | [Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF) | `Q4_K_M` | 2,74 GB |
| Autovervollständigung | [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF) | `i1-Q5_K_M` | 3,02 GB |
| Semantische Suche | EmbeddingGemma 2 | `Q8_0` | 0,31 GB |
| Sprechertrennung | Nemotron 3 (Vorschau) über FluidAudio | Core ML | ca. 0,20 GB |

Die kompakte Mac-Transkriptionsstufe nutzt [Qwen3-ASR 0.6B (LokalBot v1)](https://huggingface.co/stevyhacker/Qwen3-ASR-0.6B-LokalBot-GGUF) (1,02 GB, GGUF Q8_0, Apache-2.0). Die Tabelle führt keine Hilfsmodelle auf. Diese werden heruntergeladen, sobald die jeweilige Funktion sie zum ersten Mal benötigt: Bei Qwen3-ASR ergänzt die Sprechertrennung ein Modell für Wortzeitmarken von etwa 1 GB; für Files kommt ein Bild- und Audio-Projektor mit 555 MB hinzu.

Qwen3-ASR deckt 52 Sprachen und Dialekte ab. Alternativen für die Transkription sind Parakeet, Granite Speech, Whisper large-v3 turbo, SenseVoice für Chinesisch, Japanisch und Koreanisch sowie GigaAM für Russisch. Pyannote Community-1 bleibt für die Sprechertrennung verfügbar. Lightweight nutzt kleinere Modelle, etwa LFM2.5 1.2B Instruct (0,73 GB) für die Autovervollständigung. Die Auswahl kann sich von Version zu Version ändern. In den Einstellungen stehen aktive Modelle und verfügbare Vorgaben. Geschwindigkeit und Speicherbedarf hängen von Rechner, Modell, Kontextlänge und weiteren laufenden Anwendungen ab.

Unter Windows und Linux transkribiert standardmäßig Qwen3-ASR 0.6B über sherpa-onnx. Optional sind Parakeet v3 und v2, SenseVoice, GigaAM Russian und Whisper turbo. Die Sprechertrennung verwendet pyannote-Segmentierung und TitaNet, die Autovervollständigung wie am Mac [Gemma 4 E2B (LokalBot v4)](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF). Zusammenfassungen ([Qwen3.5 4B (LokalBot v4)](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF)) und Suche (EmbeddingGemma 2) verwenden die gleichen Modelle wie am Mac. Der Standarddownload umfasst etwa 4 GB. llama.cpp läuft auf einer Vulkan-GPU, experimentell mit CUDA oder auf der CPU.

[Interaktive Rangliste](https://www.lokalbot.com/benchmarks) · [Hardware- und RAM-Rechner](https://www.lokalbot.com/hardware) · [SaaS-Kostenrechner](https://www.lokalbot.com/calculator) · [Agent Wrapped](https://www.lokalbot.com/wrapped) · [Hugging Face Benchmark Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks) · [Modellsammlung auf Hugging Face](https://huggingface.co/collections/stevyhacker/lokalbot-recommended-local-stack) · [Projektbenchmarks](Benchmarks/README.md) · [Modellkatalog](LokalBot/Engines/ModelCatalog.swift) · [Implementierung der Suche](LokalBot/Services/Search/EmbeddingIndex.swift) · [Modelle und Laufzeit](Docs/development/llm-runtime.md)

<a id="privacy--verify-it"></a>
<a id="privacy"></a>

## Datenschutz

**Deine Arbeit ist persönlich. Sie sollte standardmäßig auf deinem Rechner bleiben.**

Aufnahme und eingebaute KI-Verarbeitung laufen auf deinem Rechner. LokalBot hat kein Kontosystem, keinen Analysedienst und kein Telemetrie-Backend. Deine Bibliothek liegt in lokalen Dateien und in SQLite unter deinem Benutzerkonto.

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

- **Du wählst, was erfasst wird.** Standardmäßig wird nur die Aktivität erfasst. Sichtbarer Bildschirmtext und verschlüsselte Bildschirmfotos sind gesondert zu aktivieren. Du kannst die Erfassung jederzeit pausieren oder Apps und Domains ausschließen. Die Erkennung hat Grenzen. Schließe deshalb Inhalte aus, die keinesfalls gespeichert werden sollen.
- **Du kontrollierst die Aufbewahrung.** Erfasster Bildschirmtext und Bildschirmfotos laufen standardmäßig nach 14 Tagen ab. Du kannst die Frist ändern oder einen Moment ausdrücklich speichern, bis du seine dauerhafte Speicherung aufhebst oder ihn löschst.
- **Der Netzwerkzugriff hat Grenzen.** Modelle, Updates und optionale Agentenlaufzeiten werden heruntergeladen. Automatische Updateprüfungen lassen sich deaktivieren. Ein externer Modellserver erhält Kontext erst, nachdem du seinen Ursprung freigegeben hast. Der optionale Agent Mode und externe CLI/MCP-Clients haben separate Berechtigungen und Regeln für den Umgang mit Daten.
- **Dein Mobilgerät bekommt nur nach dem Koppeln eine Kopie.** **Settings → Phones & tablets** ist standardmäßig deaktiviert. Nach der Aktivierung sendet der Mac die von dir gewählten Daten Ende-zu-Ende-verschlüsselt über das lokale Netz oder Tailscale an gekoppelte Geräte, ohne LokalBot-Server. Bildschirmfotos, Bildschirmtext, E-Mail-Adressen von Teilnehmenden und Stimmprofile werden nicht geteilt. Ein gekoppeltes Smartphone kann Besprechungen aufnehmen und auf demselben Weg senden. Der Mac verarbeitet die Aufnahme; danach löscht das Smartphone seine Kopie.

Um die lokale Verarbeitung zu prüfen, lade die Modelle herunter, wähle das eingebaute Backend, schalte automatische Updateprüfungen aus und beobachte den Netzwerkverkehr während Aufnahme, Transkription und Zusammenfassung. Genehmigte Agentenbefehle und externe Clients sind getrennte Datenwege.

[Vollständige Datenschutzerklärung](PRIVACY.md) · [Sicherheitsproblem vertraulich melden](SECURITY.md)

<a id="download"></a>
<a id="get-started"></a>

## Erste Schritte

LokalBot läuft auf Apple-Silicon-Macs ab macOS 15. Windows und Linux sind in der Alpha-Phase. Halte Speicherplatz für die ausgewählten Modelle bereit: **Settings → Models** zeigt Downloadgrößen und Verfügbarkeit. Der Speicherbedarf hängt von den gewählten Modellen ab.

| | macOS | Windows (Alpha) | Linux (Alpha) |
| --- | --- | --- | --- |
| Voraussetzungen | Apple Silicon (M1 oder neuer), macOS 15+ | Windows 10 oder 11, x64 | x86_64 mit glibc ab 2.39 (Ubuntu 24.04, Debian 13, Fedora 40 oder neuer), PulseAudio oder PipeWire sowie Vulkan- oder OpenGL-Treiber |
| Installation | [`LokalBot-<version>-macos-arm64.dmg`](https://github.com/stevyhacker/lokalbot/releases/latest) öffnen und LokalBot in den Programme-Ordner ziehen. Oder `brew install --cask stevyhacker/tap/lokalbot`. | `winget install LokalBot` oder [`LokalBot-<version>-windows-x86_64-setup.exe`](https://github.com/stevyhacker/lokalbot/releases/latest) laden. Die Installation für dein Benutzerkonto erstellt eine Startmenü-Verknüpfung, setzt `lokalbot-cli` in den `PATH` und benötigt keine Administratorrechte (für die systemweite IT-Bereitstellung `/ALLUSERS /VERYSILENT`). Auch per [Scoop](https://github.com/stevyhacker/scoop-bucket): `scoop bucket add lokalbot https://github.com/stevyhacker/scoop-bucket && scoop install lokalbot/lokalbot`. Da die App noch nicht signiert ist, fragt SmartScreen nach: **More info → Run anyway**. Dasselbe Release bietet eine portable ZIP-Datei. | [`LokalBot-<version>-linux-x86_64.tar.gz`](https://github.com/stevyhacker/lokalbot/releases/latest) entpacken und `./install.sh` ausführen, um LokalBot ins Anwendungsmenü aufzunehmen. Alternativ das `.deb`- (Debian, Ubuntu), `.rpm`- (Fedora, openSUSE) oder Arch-Paket aus demselben Release installieren. Das `.deb` und unter Fedora das `.rpm` ergänzen das LokalBot-Repository, sodass `sudo apt upgrade` bzw. `sudo dnf upgrade` neue Versionen installieren. Beim Arch-Paket meldet LokalBot Updates, installiert sie aber nicht selbst. |
| Deine Bibliothek | `~/Library/Application Support/me.dotenv.LokalBot` | `%LOCALAPPDATA%\LokalBot` | `~/.local/share/LokalBot` |

Eine auf einer Plattform angelegte Bibliothek lässt sich auch auf den anderen öffnen. Noch sind nicht alle Mac-Funktionen unter Windows und Linux verfügbar; siehe die [Funktionsübersicht](LinuxWindows/README.md#what-works-where).

**Auf dem Smartphone oder Tablet:** Lade die Begleit-App im [App Store](https://apps.apple.com/app/id6836773709) (iOS und iPadOS ab 18) oder bei [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion) (Android ab 10) und kopple sie unter **Settings → Phones & tablets**. Siehe [Auf dem Smartphone und Tablet](#on-your-phone).

1. **Installiere die App** für deine Plattform und öffne sie.
2. **Wähle, was erfasst wird.** Prüfe die Aufnahmeoptionen: automatisch erkennen, vorher fragen oder manuell aufnehmen. Die Tagesaufzeichnung beginnt nur mit Aktivität. Bildschirmtext und Bildschirmfotos benötigen eine separate Freigabe. Erteile nur Berechtigungen für aktivierte Funktionen.
3. **Lass die Modelle herunterladen.** Die eingebauten Funktionen für Transkription, Suche, Zusammenfassungen und Schreiben können danach offline arbeiten. Du brauchst dafür weder einen eigenen Modellserver noch einen API-Schlüssel.

**Als ersten Test:** Mach eine kurze Aufnahme, lass sie transkribieren und suche nach einem Satz, den du gesagt hast. Öffne die gefundene Stelle. Bildschirmgedächtnis oder Schreibfunktionen kannst du später ergänzen.

Informiere die Teilnehmenden vor einer Aufnahme und hole ihre Zustimmung ein.

[Versionshinweise](https://github.com/stevyhacker/lokalbot/releases) · [Hilfe zur Einrichtung](SUPPORT.md) · [Homebrew-Optionen](Distribution/homebrew/README.md) · [Anleitung für Windows und Linux](LinuxWindows/README.md)

## FAQ

<details>
<summary><strong>Nimmt ein Bot an meinen Besprechungen teil?</strong></summary>

Nein. LokalBot zeichnet Mikrofon und Ton der Besprechungs-App auf deinem Rechner auf. Unter Windows und Linux wird, wenn möglich, nur die Besprechungs-App aufgenommen, sonst der gesamte Ton des Rechners. Die Unterscheidung der Audioquellen ist unabhängig von der Erkennung einzelner Personen. Ist keine Systemtonaufnahme möglich, warnt die App, dass nur das Mikrofon aufgenommen wird. Hole vor jeder Aufnahme die Zustimmung der Teilnehmenden ein.

</details>

<details>
<summary><strong>Zeichnet LokalBot alles auf meinem Bildschirm auf?</strong></summary>

Nein. Bei einer Neuinstallation wird nur Aktivität erfasst; auch das lässt sich abschalten. Das Speichern sichtbaren Texts oder von Bildschirmfotos erfordert eine eigene Freigabe und die entsprechenden Betriebssystemberechtigungen (unter Linux abhängig von Bedienungshilfen und Screenshot-Unterstützung der Desktopumgebung). Ausgeschlossene Apps und Domains sowie geschützte Felder werden übersprungen. Private Browserfenster werden erfasst, sofern du den Browser oder die Website nicht ausschließt. Erkannte Zugangsdaten werden unkenntlich gemacht und zugehörige Pixel verworfen; die Erkennung ist nicht fehlerfrei. Siehe [PRIVACY.md](PRIVACY.md).

</details>

<details>
<summary><strong>Kann ich meine Notizen mitnehmen?</strong></summary>

Ja. Aktiviere **Meeting note export**, um für jede Besprechung eine Markdown-Datei mit Zusammenfassung, Aufgaben, beteiligten Personen und Projekten sowie Transkript in einem Ordner deiner Wahl abzulegen, z. B. in einem Obsidian-Vault oder Logseq-Graphen. Du kannst auch einzelne Besprechungen exportieren, eine Tagesnotiz schreiben oder Entwürfe durch lokale Abläufe speichern lassen. Das sind gewöhnliche unverschlüsselte Dateien. Jeder Dienst, mit dem du sie synchronisierst, hat eigene Datenschutzeinstellungen. Siehe [Besprechungstranskripte in Obsidian](https://www.lokalbot.com/meeting-transcripts-obsidian-markdown).

</details>

<details>
<summary><strong>Läuft LokalBot unter Windows oder Linux?</strong></summary>

Ja, als Alpha. Die native Rust-App nutzt die gleichen Seiten, Modelle für Zusammenfassungen und Suche und das gleiche Bibliotheksformat. Eine Bibliothek kann daher zwischen Rechnern wechseln. Verschlüsselte Einträge wie Ask-Verlauf, Personal Context, Bildschirmfotos und gespeicherte Stimmen lassen sich nur auf dem Rechner öffnen, der sie gespeichert hat. Gmail in Besprechungsübersichten ist bisher nur am Mac verfügbar. Unter Wayland hängen einige Funktionen von der Desktopumgebung ab. Siehe die [Funktionsübersicht](LinuxWindows/README.md#what-works-where).

</details>

<details>
<summary><strong>Gibt es eine Smartphone-App?</strong></summary>

Ja. Für iPhone und iPad (iOS und iPadOS ab 18) im [App Store](https://apps.apple.com/app/id6836773709) und für Android (ab Version 10) bei [Google Play](https://play.google.com/store/apps/details?id=me.dotenv.lokalbot.companion). Diese Apps ergänzen LokalBot auf deinem Rechner. Sie können freigegebene Besprechungen, Aufgaben und Tagesrückblicke offline lesen und durchsuchen, Besprechungen für die Transkription auf dem Rechner aufnehmen und deine Fragen an den Rechner senden. Die Freigabe bleibt aus, bis du **Settings → Phones & tablets** aktivierst. Die Kopie wird Ende-zu-Ende-verschlüsselt über dein lokales Netz oder Tailscale übertragen, nie über einen LokalBot-Server.

</details>

<a id="contributing--security"></a>

## Mitwirken

Fehlerberichte, Doku-Verbesserungen und Codebeiträge sind willkommen. [Melde einen Fehler](https://github.com/stevyhacker/lokalbot/issues/new/choose) mit Schritten zur Reproduktion, erwartetem und tatsächlichem Verhalten, App-Version, Betriebssystem samt Version (bei Linux auch Distribution, Desktopumgebung und X11 oder Wayland), Chip bzw. CPU und GPU, Arbeitsspeicher und ausgewählten Modellen. Teile dabei keine privaten Aufnahmen oder Transkripte.

Fragen, Ideen oder einen hilfreichen Ablauf? Starte einen Thread in den [Diskussionen](https://github.com/stevyhacker/lokalbot/discussions).

Bei größeren Änderungen [öffne zuerst ein Issue](https://github.com/stevyhacker/lokalbot/issues), um die Vorgehensweise zu besprechen. Siehe [CONTRIBUTING.md](CONTRIBUTING.md), den [Verhaltenskodex](CODE_OF_CONDUCT.md), die [Arbeitsregeln](AGENTS.md) und die [Entwicklungsanleitung](DEVELOPMENT.md). Halte Pull Requests fokussiert und dokumentiere deine Prüfungen in der [PR-Vorlage](.github/PULL_REQUEST_TEMPLATE.md). Bei einer sichtbaren Änderung zeige dieselben Schritte vor und nach der Änderung auf master und deinem Branch mit Beispieldaten, nicht mit eigenen Besprechungen oder Nachrichten ([Beispiel](https://github.com/stevyhacker/lokalbot/pull/578#issuecomment-7078094930)). Führe UI-Tests in der gehosteten CI oder auf einem externen Runner aus. Hardware-Benchmarks für M1, M2, M3, Windows und Linux sind willkommen. Siehe [Benchmarks/README.md](Benchmarks/README.md#contribute-hardware-benchmarks).

<a id="build-from-source"></a>

**Aus dem Quellcode bauen:** Siehe [Build from source](DEVELOPMENT.md#build-from-source) und [Find your way around the code](DEVELOPMENT.md#find-your-way-around-the-code) in der Entwicklungsanleitung.

## Lizenz und Danksagung

LokalBot ist freie Software unter der [GPLv3](LICENSE). Der aus [Cotabby](https://github.com/FuJacob/cotabby) übernommene Code der Autovervollständigung bleibt unter der [AGPLv3](LICENSES/AGPL-3.0.txt). Andere Komponenten und Modelle von Drittanbietern behalten ihre jeweiligen Lizenzen; siehe die [Hinweise zu Drittanbietern](THIRD_PARTY_NOTICES.md).

### Richtlinie zur Codesignierung

Die kostenlose Codesignierung stellt [SignPath.io](https://signpath.io) bereit. Das Zertifikat stammt von der [SignPath Foundation](https://signpath.org).

- **Geltungsbereich:** Windows-Release-Programme (`lokalbot.exe`, `lokalbot-cli.exe`) und der Inno-Setup-Installer (`LokalBot-<version>-windows-x86_64-setup.exe`), die aus diesem Repository in GitHub Actions gebaut werden. Externe Laufzeit-DLLs werden nicht erneut signiert.
- **Committer und Prüfende:** Verantwortliche des Repositorys `stevyhacker/LokalBot`.
- **Freigabe:** Der Repository-Inhaber (`@stevyhacker`) prüft und genehmigt Signaturanfragen für die Veröffentlichung manuell in SignPath.
- **Datenschutz:** Das Programm überträgt keine Informationen an andere vernetzte Systeme, außer dies wird ausdrücklich von den Nutzenden oder der Person angefordert, die das Programm installiert oder bedient. Siehe [PRIVACY.md](PRIVACY.md) und [lokalbot.com/privacy](https://www.lokalbot.com/privacy).

Entwickelt mit [llama.cpp](https://github.com/ggml-org/llama.cpp), [speech-swift](https://github.com/soniqo/speech-swift), [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [WhisperKit](https://github.com/argmaxinc/WhisperKit), [FluidAudio](https://github.com/FluidInference/FluidAudio), [Sparkle](https://github.com/sparkle-project/Sparkle), [XcodeGen](https://github.com/yonaskolb/XcodeGen), [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), [GPUI Kit](https://github.com/longbridge/gpui-kit) und [ONNX Runtime](https://github.com/microsoft/onnxruntime). Zu den Modellen gehören [Qwen3-ASR](https://huggingface.co/Qwen), [IBM Granite Speech](https://huggingface.co/ibm-granite), [Parakeet](https://huggingface.co/nvidia) und [LFM2.5](https://huggingface.co/LiquidAI). Die Autovervollständigung geht auf den Open-Source-Code von [Cotabby](https://cotabby.app) zurück.

<sub>Übersetzt aus dem englischen README (Stand: 15. Dezember 2026, Commit `f49206ad`). Bei Abweichungen ist die [englische Fassung](README.md) maßgeblich.</sub>
