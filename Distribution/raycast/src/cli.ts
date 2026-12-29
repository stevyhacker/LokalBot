import { execFile, spawn } from "node:child_process";
import { promisify } from "node:util";
import { Toast, getPreferenceValues, open, showToast } from "@raycast/api";

const execFileAsync = promisify(execFile);

const APP_PATH = "/Applications/LokalBot.app";
const HELPER_PATH = "/Contents/Helpers/lokalbot-cli";
export const FALLBACK_CLI = APP_PATH + HELPER_PATH;

export function appPath(): string {
  const { cliPath } = getPreferenceValues<Preferences>();
  return cliPath?.startsWith("/") && cliPath.endsWith(`.app${HELPER_PATH}`)
    ? cliPath.slice(0, -HELPER_PATH.length)
    : APP_PATH;
}

export class CliMissingError extends Error {}

export async function resolveCli(): Promise<string> {
  const prefs = getPreferenceValues<Preferences>();
  for (const candidate of [prefs.cliPath || "lokalbot-cli", FALLBACK_CLI]) {
    try {
      await execFileAsync(candidate, ["--help"], { timeout: 5_000 });
      return candidate;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        continue;
      }
      return candidate;
    }
  }
  throw new CliMissingError("lokalbot-cli not found");
}

export async function runCliJson<T>(
  args: string[],
  options: { signal?: AbortSignal } = {},
): Promise<T> {
  let cli: string;
  try {
    cli = await resolveCli();
  } catch {
    throw new CliMissingError(
      "Install LokalBot — https://github.com/stevyhacker/lokalbot/releases",
    );
  }
  const { stdout } = await execFileAsync(cli, args, {
    maxBuffer: 32 * 1024 * 1024,
    signal: options.signal,
  });
  return JSON.parse(stdout) as T;
}

export async function runCli<T>(...args: string[]): Promise<T> {
  return runCliJson<T>(args);
}

export async function runCliPath(...args: string[]): Promise<string> {
  const cli = await resolveCli();
  const { stdout } = await execFileAsync(cli, args);
  return stdout.trim();
}

export async function revealMeeting(meetingId: string) {
  const toast = await showToast({
    style: Toast.Style.Animated,
    title: "Locating meeting…",
  });
  try {
    const folder = await runCliPath("path", meetingId);
    if (folder) {
      await open(folder);
      toast.hide();
    } else {
      toast.style = Toast.Style.Failure;
      toast.title = "No files found for this meeting";
    }
  } catch (err) {
    toast.style = Toast.Style.Failure;
    toast.title = "Could not reveal in Finder";
    toast.message = err instanceof Error ? err.message : String(err);
  }
}

export class CliOutdatedError extends Error {}

export interface AskSource {
  meeting_id: string;
  title: string;
  date: string;
}

export interface AskOutcome {
  status: "answered" | "not_found" | "error";
  code?: string;
  text: string;
  sources: AskSource[];
}

export async function runAsk(
  args: string[],
  options: { input?: string; signal?: AbortSignal } = {},
): Promise<AskOutcome> {
  let cli: string;
  try {
    cli = await resolveCli();
  } catch {
    throw new CliMissingError(
      "Install LokalBot — https://github.com/stevyhacker/lokalbot/releases",
    );
  }
  return runAskWith(cli, args, options);
}

export function runAskWith(
  cli: string,
  args: string[],
  options: { input?: string; signal?: AbortSignal } = {},
): Promise<AskOutcome> {
  return new Promise((resolve, reject) => {
    const child = spawn(cli, args, { signal: options.signal });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => (stdout += chunk));
    child.stderr.on("data", (chunk: string) => (stderr += chunk));
    child.on("error", reject);
    child.stdin.on("error", () => undefined);
    child.on("close", () => {
      try {
        resolve(JSON.parse(stdout) as AskOutcome);
      } catch {
        if (/Unexpected argument '(ask|reply)'/.test(stderr)) {
          reject(
            new CliOutdatedError(
              "Update LokalBot to the latest version to ask it from Raycast.",
            ),
          );
        } else {
          reject(
            new Error(stderr.trim() || "lokalbot-cli returned no answer."),
          );
        }
      }
    });
    child.stdin.end(options.input ?? "");
  });
}

export interface CliErrorDescription {
  title: string;
  message: string;
  openApp?: boolean;
}

export function describeAskError(outcome: AskOutcome): CliErrorDescription {
  switch (outcome.code) {
    case "access_disabled":
      return {
        title: "Turn on meeting library access",
        message:
          "In LokalBot, open Settings → AI agents (External Agents, or Privacy → External agents, in earlier versions), turn on “Allow external agents to read your LokalBot data”, and tick Meetings.",
      };
    case "app_not_running":
      return {
        title: "Open LokalBot",
        message:
          "Answers use LokalBot's local model, so the LokalBot app needs to be running. Open it and try again.",
      };
    case "model_loading_timeout":
      return {
        title: "The model is still loading",
        message:
          "The first question after LokalBot starts takes the longest. Try again in a moment.",
      };
    default:
      return { title: "LokalBot could not answer", message: outcome.text };
  }
}

function cliErrorText(error: unknown): string {
  if (error && typeof error === "object" && "stderr" in error) {
    const stderr = (error as { stderr?: unknown }).stderr;
    if (typeof stderr === "string" && stderr.trim()) {
      return stderr.trim();
    }
  }
  return error instanceof Error ? error.message : String(error);
}

export function describeFilesError(error: unknown): CliErrorDescription {
  if (error instanceof CliMissingError) {
    return { title: "LokalBot CLI not found", message: error.message };
  }
  const text = cliErrorText(error);
  if (text.includes("[files_access_disabled]")) {
    return {
      title: "Turn on Files access",
      message:
        "In LokalBot, open Settings → AI agents, turn on “Allow external agents to read your LokalBot data”, and tick Files.",
      openApp: true,
    };
  }
  if (text.includes("[files_unavailable]")) {
    return {
      title: "No indexed folders yet",
      message:
        "In LokalBot, open Settings → Files, turn on Files, and choose folders to index.",
      openApp: true,
    };
  }
  if (/Unexpected argument 'search-files'/.test(text)) {
    return {
      title: "Update LokalBot",
      message:
        "Update LokalBot to the latest version to search indexed files from Raycast.",
    };
  }
  return { title: "Search failed", message: text };
}
