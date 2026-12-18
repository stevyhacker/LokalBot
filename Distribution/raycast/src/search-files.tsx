import { homedir } from "node:os";
import { dirname } from "node:path";
import { Action, ActionPanel, Icon, Keyboard, List } from "@raycast/api";
import type { LaunchProps } from "@raycast/api";
import { useEffect, useState } from "react";
import {
  APP_PATH,
  CliErrorDescription,
  describeFilesError,
  runCliJson,
} from "./cli";

interface FileSearchHit {
  id: number;
  path: string;
  name: string;
  kind: string;
  page?: number;
  seconds?: number;
  modified: string;
  taken?: string;
  size: number;
  excerpt?: string;
  passage?: string;
}

interface FileSearchReport {
  results?: FileSearchHit[];
}

type FileKindFilter =
  "all" | "doc" | "pdf" | "screenshot" | "image" | "audio" | "video";

type SearchState =
  | { kind: "loading" }
  | { kind: "ready"; hits: FileSearchHit[] }
  | { kind: "error"; error: CliErrorDescription };

const HOME_DIR = homedir();

const FILE_KINDS: readonly {
  value: FileKindFilter;
  title: string;
  icon?: Icon;
}[] = [
  { value: "all", title: "All Kinds" },
  { value: "doc", title: "Documents", icon: Icon.TextDocument },
  { value: "pdf", title: "PDFs", icon: Icon.Document },
  { value: "screenshot", title: "Screenshots", icon: Icon.Window },
  { value: "image", title: "Images", icon: Icon.Image },
  { value: "audio", title: "Audio", icon: Icon.Microphone },
  { value: "video", title: "Video", icon: Icon.Video },
];

const KIND_ICONS: Record<string, Icon> = Object.fromEntries(
  FILE_KINDS.filter((option) => option.icon !== undefined).map((option) => [
    option.value,
    option.icon as Icon,
  ]),
);

const KIND_TITLES: Record<FileKindFilter, string> = Object.fromEntries(
  FILE_KINDS.map((option) => [option.value, option.title]),
) as Record<FileKindFilter, string>;

function cleanSnippet(snippet: string): string {
  return snippet
    .replace(/^#+\s*/gm, "")
    .replace(/\s+/g, " ")
    .trim();
}

function escapeMarkdown(text: string): string {
  return text.replace(/[\\`*_{}[\]()#+\-!<>|~]/g, "\\$&");
}

function shortenPath(filePath: string): string {
  if (filePath === HOME_DIR) return "~";
  return filePath.startsWith(`${HOME_DIR}/`)
    ? `~${filePath.slice(HOME_DIR.length)}`
    : filePath;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[unitIndex]}`;
}

function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(total / 60);
  const remainder = total % 60;
  return `${minutes}:${String(remainder).padStart(2, "0")}`;
}

function parseTimestamp(timestamp: string): Date | null {
  const parsed = new Date(timestamp);
  return Number.isNaN(parsed.getTime()) ? null : parsed;
}

function formatLocalDate(date: Date): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function FileHitItem(props: {
  hit: FileSearchHit;
  showingDetail: boolean;
  onToggleDetail: () => void;
}) {
  const { hit, showingDetail, onToggleDetail } = props;
  const passage = hit.passage?.trim() ?? "";
  const excerpt = hit.excerpt?.trim() ?? "";
  const rawPassage = passage || excerpt;
  const displayPath = shortenPath(hit.path);
  const subtitleText = excerpt || passage;
  const subtitle = subtitleText
    ? cleanSnippet(subtitleText)
    : shortenPath(dirname(hit.path));
  const timestampDate = parseTimestamp(hit.taken ?? hit.modified);
  const dateLabel = hit.taken ? "Taken" : "Modified";
  const markdown = rawPassage
    ? escapeMarkdown(rawPassage)
    : `**${escapeMarkdown(hit.name)}**\n\n${escapeMarkdown(displayPath)}`;
  const accessories: List.Item.Accessory[] = [
    ...(hit.page !== undefined ? [{ tag: `p. ${hit.page}` }] : []),
    ...(hit.seconds !== undefined
      ? [{ tag: formatDuration(hit.seconds) }]
      : []),
    { tag: hit.kind },
    ...(timestampDate ? [{ date: timestampDate, tooltip: dateLabel }] : []),
  ];

  return (
    <List.Item
      icon={KIND_ICONS[hit.kind] ?? Icon.Document}
      title={hit.name}
      subtitle={showingDetail ? undefined : subtitle}
      keywords={[
        displayPath,
        hit.kind,
        ...(subtitleText ? [cleanSnippet(subtitleText)] : []),
      ]}
      accessories={showingDetail ? undefined : accessories}
      detail={
        <List.Item.Detail
          markdown={markdown}
          metadata={
            <List.Item.Detail.Metadata>
              <List.Item.Detail.Metadata.Label
                title="Path"
                text={displayPath}
              />
              <List.Item.Detail.Metadata.Label title="Kind" text={hit.kind} />
              {hit.page !== undefined ? (
                <List.Item.Detail.Metadata.Label
                  title="Page"
                  text={String(hit.page)}
                />
              ) : null}
              {hit.seconds !== undefined ? (
                <List.Item.Detail.Metadata.Label
                  title="Timestamp"
                  text={formatDuration(hit.seconds)}
                />
              ) : null}
              {timestampDate ? (
                <List.Item.Detail.Metadata.Label
                  title={dateLabel}
                  text={formatLocalDate(timestampDate)}
                />
              ) : null}
              <List.Item.Detail.Metadata.Label
                title="Size"
                text={formatBytes(hit.size)}
              />
            </List.Item.Detail.Metadata>
          }
        />
      }
      actions={
        <ActionPanel>
          <Action.Open title="Open File" target={hit.path} />
          <Action.ShowInFinder path={hit.path} />
          <Action
            title={showingDetail ? "Hide Passage" : "Show Passage"}
            icon={Icon.Sidebar}
            shortcut={{ modifiers: ["cmd"], key: "d" }}
            onAction={onToggleDetail}
          />
          <Action.CopyToClipboard
            title="Copy Path"
            content={hit.path}
            shortcut={Keyboard.Shortcut.Common.CopyPath}
          />
          {rawPassage ? (
            <Action.CopyToClipboard
              title="Copy Passage"
              content={rawPassage}
              shortcut={Keyboard.Shortcut.Common.Copy}
            />
          ) : null}
        </ActionPanel>
      }
    />
  );
}

export default function Command(
  props: LaunchProps<{ arguments: { query: string } }>,
) {
  const query = props.arguments.query.trim();
  const [kind, setKind] = useState<FileKindFilter>("all");
  const [state, setState] = useState<SearchState>({ kind: "loading" });
  const [showingDetail, setShowingDetail] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!query) return;
    const controller = new AbortController();
    setState({ kind: "loading" });
    const args = [
      "search-files",
      "--limit",
      "25",
      ...(kind === "all" ? [] : ["--kind", kind]),
      "--",
      query,
    ];
    runCliJson<FileSearchReport>(args, { signal: controller.signal })
      .then((report) => {
        if (controller.signal.aborted) return;
        const hits = Array.isArray(report?.results) ? report.results : [];
        setState({ kind: "ready", hits });
      })
      .catch((err: unknown) => {
        if (controller.signal.aborted) return;
        setState({ kind: "error", error: describeFilesError(err) });
      });
    return () => controller.abort();
  }, [query, kind, revision]);

  if (!query) {
    return (
      <List>
        <List.EmptyView
          title="Enter words to search"
          description="Provide one or more words to search your indexed files."
        />
      </List>
    );
  }

  const hits = state.kind === "ready" ? state.hits : [];

  return (
    <List
      isLoading={state.kind === "loading"}
      isShowingDetail={showingDetail && hits.length > 0}
      searchBarAccessory={
        <List.Dropdown
          tooltip="Filter by File Kind"
          value={kind}
          onChange={(value) => setKind(value as FileKindFilter)}
        >
          {FILE_KINDS.map((option) => (
            <List.Dropdown.Item
              key={option.value}
              title={option.title}
              value={option.value}
            />
          ))}
        </List.Dropdown>
      }
    >
      {state.kind === "error" ? (
        <List.EmptyView
          title={state.error.title}
          description={state.error.message}
          actions={
            <ActionPanel>
              {state.error.openApp ? (
                <Action.Open
                  title="Open LokalBot"
                  icon={Icon.AppWindow}
                  target={APP_PATH}
                />
              ) : null}
              <Action
                title="Try Again"
                icon={Icon.ArrowClockwise}
                shortcut={Keyboard.Shortcut.Common.Refresh}
                onAction={() => setRevision((value) => value + 1)}
              />
            </ActionPanel>
          }
        />
      ) : state.kind === "ready" && hits.length === 0 ? (
        <List.EmptyView
          title={`No matches for “${query}”`}
          description={
            kind === "all" ? undefined : `No ${KIND_TITLES[kind]} matched.`
          }
        />
      ) : (
        hits.map((hit, index) => (
          <FileHitItem
            key={`${hit.id}-${hit.path}-${index}`}
            hit={hit}
            showingDetail={showingDetail}
            onToggleDetail={() => setShowingDetail((value) => !value)}
          />
        ))
      )}
    </List>
  );
}
