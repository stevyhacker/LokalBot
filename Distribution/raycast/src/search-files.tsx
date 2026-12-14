import { homedir } from "node:os";
import { dirname } from "node:path";
import { Action, ActionPanel, Icon, Keyboard, List } from "@raycast/api";
import type { LaunchProps } from "@raycast/api";
import { useEffect, useState } from "react";
import { CliMissingError, describeFilesError, runCli } from "./cli";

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
  query: string;
  matched_by: string;
  results: FileSearchHit[];
  note: string;
}

interface FilesErrorState {
  title: string;
  message: string;
  openApp?: boolean;
}

const FILE_KINDS = [
  { value: "all", title: "All Kinds" },
  { value: "doc", title: "Documents" },
  { value: "pdf", title: "PDFs" },
  { value: "screenshot", title: "Screenshots" },
  { value: "image", title: "Images" },
  { value: "audio", title: "Audio" },
  { value: "video", title: "Video" },
];

function cleanSnippet(snippet: string): string {
  return snippet
    .replace(/^#+\s*/gm, "")
    .replace(/\s+/g, " ")
    .trim();
}

function shortenPath(filePath: string): string {
  const home = homedir();
  return filePath.startsWith(`${home}/`)
    ? `~${filePath.slice(home.length)}`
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

function iconForKind(kind: string): Icon {
  switch (kind) {
    case "pdf":
      return Icon.Document;
    case "doc":
      return Icon.TextDocument;
    case "screenshot":
      return Icon.Window;
    case "image":
      return Icon.Image;
    case "audio":
      return Icon.Microphone;
    case "video":
      return Icon.Video;
    default:
      return Icon.Document;
  }
}

export default function Command(
  props: LaunchProps<{ arguments: { query: string } }>,
) {
  const query = props.arguments.query.trim();
  const [kind, setKind] = useState("all");
  const [hits, setHits] = useState<FileSearchHit[] | null>(null);
  const [missing, setMissing] = useState(false);
  const [error, setError] = useState<FilesErrorState | null>(null);
  const [showingDetail, setShowingDetail] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!query) return;
    let cancelled = false;
    setHits(null);
    setError(null);
    const args = [
      "search-files",
      query,
      "--limit",
      "25",
      ...(kind === "all" ? [] : ["--kind", kind]),
    ];
    runCli<FileSearchReport>(...args)
      .then((report) => {
        if (!cancelled) setHits(report.results);
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        if (err instanceof CliMissingError) {
          setMissing(true);
        } else {
          setError(describeFilesError(err));
        }
      });
    return () => {
      cancelled = true;
    };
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

  if (missing) {
    return (
      <List>
        <List.EmptyView
          title="LokalBot CLI not found"
          description="Install LokalBot — https://github.com/stevyhacker/lokalbot/releases"
        />
      </List>
    );
  }

  return (
    <List
      isLoading={hits === null && error === null}
      isShowingDetail={showingDetail && Boolean(hits?.length)}
      searchBarAccessory={
        <List.Dropdown
          tooltip="Filter by File Kind"
          value={kind}
          onChange={setKind}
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
      {error ? (
        <List.EmptyView
          title={error.title}
          description={error.message}
          actions={
            <ActionPanel>
              {error.openApp ? (
                <Action.Open
                  title="Open LokalBot"
                  icon={Icon.AppWindow}
                  target="/Applications/LokalBot.app"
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
      ) : hits !== null && hits.length === 0 ? (
        <List.EmptyView
          title={`No matches for “${query}”`}
          description={kind === "all" ? undefined : `No ${kind} files matched.`}
        />
      ) : (
        hits?.map((hit, index) => {
          const rawPassage = hit.passage?.trim() || hit.excerpt?.trim() || "";
          const rawExcerpt = hit.excerpt?.trim() || rawPassage;
          const subtitle = rawExcerpt
            ? cleanSnippet(rawExcerpt)
            : shortenPath(dirname(hit.path));
          const timestamp = hit.taken ?? hit.modified;
          const markdown =
            rawPassage || `**${hit.name}**\n\n\`${shortenPath(hit.path)}\``;

          return (
            <List.Item
              key={`${hit.id}-${hit.path}-${index}`}
              icon={iconForKind(hit.kind)}
              title={hit.name}
              subtitle={subtitle}
              accessories={[
                ...(hit.page !== undefined ? [{ tag: `p. ${hit.page}` }] : []),
                { tag: hit.kind },
                {
                  date: new Date(timestamp),
                  tooltip: hit.taken ? "Taken" : "Modified",
                },
              ]}
              detail={
                <List.Item.Detail
                  markdown={markdown}
                  metadata={
                    <List.Item.Detail.Metadata>
                      <List.Item.Detail.Metadata.Label
                        title="Path"
                        text={shortenPath(hit.path)}
                      />
                      <List.Item.Detail.Metadata.Label
                        title="Kind"
                        text={hit.kind}
                      />
                      {hit.page !== undefined ? (
                        <List.Item.Detail.Metadata.Label
                          title="Page"
                          text={String(hit.page)}
                        />
                      ) : null}
                      <List.Item.Detail.Metadata.Label
                        title={hit.taken ? "Taken" : "Modified"}
                        text={timestamp.slice(0, 10)}
                      />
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
                    onAction={() => setShowingDetail((value) => !value)}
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
        })
      )}
    </List>
  );
}
