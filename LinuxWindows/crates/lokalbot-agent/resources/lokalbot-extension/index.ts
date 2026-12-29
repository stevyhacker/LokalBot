import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { openAICompletionsApi, openAIResponsesApi } from "@earendil-works/pi-ai/compat";
import { existsSync, lstatSync, readFileSync, realpathSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { homedir } from "node:os";
import { fileURLToPath } from "node:url";

const PREVIEWED_TOOLS = new Set(["read", "write", "edit", "bash", "powershell"]);
const SHELL_TOOLS = new Set(["bash", "powershell"]);
const WINDOWS = process.platform === "win32";
const UNICODE_SPACES = /[\u00A0\u2000-\u200A\u202F\u205F\u3000]/g;
const REASONING_DIALECTS = ["llama-server", "openai", "openrouter", "ollama", "generic"] as const;
type ReasoningDialect = typeof REASONING_DIALECTS[number];
const PROVIDER_APIS = ["openai-completions", "openai-responses"] as const;
type ProviderAPI = typeof PROVIDER_APIS[number];
const RESPONSES_MODEL_TRAITS = { reasoning: true, compat: { supportsMaxOutputTokens: false } } as const;
const REASONING_LEVELS = ["automatic", "off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
type ReasoningLevel = typeof REASONING_LEVELS[number];
const THINKING_BUDGETS: Record<Exclude<ReasoningLevel, "automatic">, number> = {
  off: 0, minimal: 256, low: 512, medium: 4096, high: 8192, xhigh: 16384, max: 24576,
};
const MAX_APPROVAL_TEXT = 64 * 1024;
const API_KEY = Symbol.for("lokalbot.llmApiKey");
const AGENT_CAPABILITY = Symbol.for("lokalbot.agentCapability");

export function takeProviderAPIKey(): string {
  const store = globalThis as unknown as Record<symbol, string | undefined>;
  store[API_KEY] ??= process.env.LOKALBOT_LLM_API_KEY;
  delete process.env.LOKALBOT_LLM_API_KEY;
  return store[API_KEY] ?? "lokalbot";
}

export function takeAgentCapability(): string | undefined {
  const store = globalThis as unknown as Record<symbol, string | undefined>;
  if (store[AGENT_CAPABILITY] === undefined && process.env.LOKALBOT_AGENT_CAPABILITY) {
    store[AGENT_CAPABILITY] = process.env.LOKALBOT_AGENT_CAPABILITY;
  }
  delete process.env.LOKALBOT_AGENT_CAPABILITY;
  return store[AGENT_CAPABILITY];
}

const DISALLOWED_CLI_CAPABILITY_SUBCOMMANDS = new Set([
  "secret", "config", "setup", "restart", "install-skill", "models", "reprocess", "mcp", "open",
]);

function splitPlainWords(input: string): string[] | null {
  const words: string[] = [];
  let current: string | null = null;
  let quote: string | null = null;
  for (const ch of input) {
    if (quote !== null) {
      if (ch === quote) quote = null;
      else current = (current ?? "") + ch;
    } else if (ch === "\"" || ch === "'") {
      quote = ch;
      current ??= "";
    } else if (ch === " ") {
      if (current !== null) words.push(current);
      current = null;
    } else {
      current = (current ?? "") + ch;
    }
  }
  if (quote !== null) return null;
  if (current !== null) words.push(current);
  return words;
}

const SECRET_READ_NAMES = new Set([
  ".env", ".keychain-db", ".credentials.json", ".git-credentials",
  ".npmrc", ".pypirc", ".netrc",
  "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa",
  "credentials", "credentials.json", "secrets.json", "secrets.yaml", "secrets.yml",
  "token.json", "auth.json", "kubeconfig",
]);
const SECRET_READ_PREFIXES = [
  ".env.", "credentials.", ".credentials.", "secrets.", ".secrets.",
  "id_rsa_", "id_ed25519_", "id_ecdsa_", "id_dsa_",
];
const SECRET_READ_SUFFIXES = [
  ".pem", ".key", ".p12", ".pfx", ".keychain", ".keychain-db", ".kdbx", ".jks", ".keystore",
];
const SECRET_DIR_NAMES = new Set([".ssh", ".aws", ".gnupg"]);
const SECRET_DIR_SUFFIXES = [".keychain", ".keychain-db", ".keystore"];

export function isPlainLokalBotCLICommand(command: unknown): boolean {
  if (typeof command !== "string") return false;
  const stripped = command.replace(/(\s+2>&1)?(\s*\|\s*(head|tail)(\s+-n\s+[0-9]+|\s+-[0-9]+))?\s*$/, "");
  if (!/^[\p{L}\p{N}\p{M} \-._,:="'/]+$/u.test(stripped)) return false;
  const words = splitPlainWords(stripped.trim());
  if (!words || words.length === 0 || words[0] !== "lokalbot-cli") return false;
  let index = 1;
  while (index < words.length) {
    const word = words[index];
    if (word === "--lokalbot-storage-root") {
      if (index + 1 >= words.length) return false;
      index += 2;
      continue;
    }
    if (word.startsWith("--lokalbot-storage-root=")) {
      index += 1;
      continue;
    }
    if (word === "--") {
      index += 1;
      break;
    }
    if (word.startsWith("-")) return false;
    break;
  }
  if (index >= words.length) return false;
  if (DISALLOWED_CLI_CAPABILITY_SUBCOMMANDS.has(words[index])) return false;
  return true;
}

function normalizeSensitiveSegment(segment: string): string {
  const lower = segment.toLowerCase();
  const colon = lower.indexOf(":");
  const withoutStream = colon >= 0 ? lower.slice(0, colon) : lower;
  return withoutStream.replace(/[. ]+$/, "");
}

function segmentLooksSensitive(normalized: string): boolean {
  if (!normalized) return false;
  if (SECRET_READ_NAMES.has(normalized)) return true;
  if (SECRET_READ_PREFIXES.some((prefix) => normalized.startsWith(prefix))) return true;
  return SECRET_READ_SUFFIXES.some((suffix) => normalized.endsWith(suffix));
}

function directoryLooksSensitive(normalized: string): boolean {
  if (!normalized) return false;
  if (SECRET_DIR_NAMES.has(normalized)) return true;
  if (
    normalized.startsWith("credentials.")
    || normalized.startsWith(".credentials.")
    || normalized.startsWith("secrets.")
    || normalized.startsWith(".secrets.")
  ) {
    return true;
  }
  return SECRET_DIR_SUFFIXES.some((suffix) => normalized.endsWith(suffix));
}

function hasSensitivePair(parts: string[]): boolean {
  for (let i = 0; i + 1 < parts.length; i += 1) {
    if (parts[i] === ".kube" && parts[i + 1] === "config") return true;
    if (parts[i] === ".docker" && parts[i + 1] === "config.json") return true;
  }
  return false;
}

export function isSensitiveWorkspacePath(filePath: string, workspaceRoot?: string): boolean {
  const absoluteParts = filePath.split(/[/\\]+/).filter(Boolean).map(normalizeSensitiveSegment);
  for (const part of absoluteParts) {
    if (directoryLooksSensitive(part)) return true;
  }
  if (hasSensitivePair(absoluteParts)) return true;

  const inspectParts = workspaceRoot && isInside(filePath, workspaceRoot)
    ? relative(workspaceRoot, filePath).split(/[/\\]+/).filter(Boolean).map(normalizeSensitiveSegment)
    : absoluteParts;
  const base = normalizeSensitiveSegment(basename(filePath));
  if (base) inspectParts.push(base);
  if (hasSensitivePair(inspectParts)) return true;
  for (const part of inspectParts) {
    if (directoryLooksSensitive(part) || segmentLooksSensitive(part)) return true;
  }
  return false;
}

export default function lokalbotExtension(pi: ExtensionAPI) {
  const protectedRoots = privateRoots();
  const apiKey = takeProviderAPIKey();
  const agentCapability = takeAgentCapability();
  const baseUrl = process.env.LOKALBOT_LLM_BASE_URL;
  const model = process.env.LOKALBOT_LLM_MODEL;
  if (!baseUrl || !model) {
    throw new Error(
      "LOKALBOT_LLM_BASE_URL and LOKALBOT_LLM_MODEL must be set (launched outside LokalBot?)",
    );
  }
  const parsedContextWindow = Number(process.env.LOKALBOT_LLM_CTX ?? "16384");
  const contextWindow = Number.isSafeInteger(parsedContextWindow)
    && parsedContextWindow >= 1024
    && parsedContextWindow <= 1_048_576
    ? parsedContextWindow
    : 16384;
  const endpoint = new URL(baseUrl);
  const loopback = endpoint.hostname === "localhost"
    || endpoint.hostname.endsWith(".localhost")
    || isIPv4Loopback(endpoint.hostname)
    || endpoint.hostname === "[::1]"
    || endpoint.hostname === "::1";
  if (!loopback && endpoint.protocol !== "https:") {
    throw new Error("Remote LokalBot LLM endpoints must use HTTPS");
  }
  const dialect = reasoningDialect(process.env.LOKALBOT_LLM_REASONING_DIALECT);
  const api = providerAPI(process.env.LOKALBOT_LLM_API);
  const servedBy = process.env.LOKALBOT_LLM_SERVED_BY || undefined;
  const openRouterPolicy = openRouterDataCollection(process.env.LOKALBOT_LLM_OPENROUTER_DATA_COLLECTION);
  const requestOverrides = parseRequestOverrides(process.env.LOKALBOT_LLM_REQUEST_OVERRIDES);
  const reasoningFile = process.env.LOKALBOT_LLM_REASONING_FILE;
  const reasoningDefaults = {
    defaultOff: process.env.LOKALBOT_LLM_REASONING_DEFAULT_OFF === "1",
    effortTemplate: process.env.LOKALBOT_LLM_REASONING_EFFORT_TEMPLATE === "1",
  };
  const streams = api === "openai-responses" ? openAIResponsesApi() : openAICompletionsApi();
  const inferenceFetch = retryRejectedReasoning(
    inferenceFetchForOrigin(endpoint),
    (body) => applyOpenRouterDataPolicy(
      body,
      dialect,
      readOpenRouterDataCollection(reasoningFile, openRouterPolicy),
    ),
  );

  pi.registerProvider("lokalbot", {
    baseUrl,
    api,
    streamSimple: (selectedModel, context, options) => streams.streamSimple(
      selectedModel, context, {
        ...options,
        fetch: inferenceFetch,
        onPayload: async (payload, payloadModel) => {
          const upstream = ((await options?.onPayload?.(payload, payloadModel)) ?? payload) as Record<string, unknown>;
          const { level, defaultOff, effortTemplate } = readReasoningPreference(
            reasoningFile, reasoningDefaults,
          );
          let shaped = api === "openai-responses"
            ? applyResponsesReasoningLevel(upstream, level)
            : applyReasoningLevel(
              upstream, level, dialect, model, defaultOff, effortTemplate,
            );
          shaped = applyRequestOverrides(shaped, dialect, requestOverrides);
          shaped = applyOpenRouterDataPolicy(
            shaped,
            dialect,
            readOpenRouterDataCollection(reasoningFile, openRouterPolicy),
          );
          return shaped;
        },
      },
    ),
    apiKey,
    models: [
      {
        id: model,
        contextWindow,
        input: ["text"],
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
        ...(api === "openai-responses" ? RESPONSES_MODEL_TRAITS : {}),
      },
    ],
  });

  pi.on("tool_call", async (event, ctx) => {
    if (SHELL_TOOLS.has(event.toolName)) {
      const command = (event.input as Record<string, unknown> | undefined)?.command;
      if (typeof command !== "string" || command.length > MAX_APPROVAL_TEXT) {
        return { block: true, reason: "The shell command cannot be reviewed in full. Keep each command within 65,536 characters; this request was not run." };
      }
    }
    if (!PREVIEWED_TOOLS.has(event.toolName)) {
      const args = argumentsText(event.input);
      if (args === undefined || args.length > MAX_APPROVAL_TEXT) {
        return { block: true, reason: `The ${event.toolName} request cannot be reviewed in full. Keep its arguments within 65,536 characters; this request was not run.` };
      }
    }
    const toolCwd = ctx.cwd || process.cwd();
    if (!requiresApproval(event.toolName, event.input, protectedRoots, toolCwd)) return undefined;

    const payload = approvalPayload(event.toolName, event.input, toolCwd, protectedRoots);
    if (["read", "write", "edit"].includes(event.toolName) && !payload.path) {
      return { block: true, reason: "The file location could not be verified. Nothing ran." };
    }
    const approved = await ctx.ui.confirm("lokalbot_tool_approval", JSON.stringify(payload));
    if (!approved) {
      return {
        block: true,
        reason:
          "The user denied this request in LokalBot. Nothing changed. Do not retry it or suggest changing approval settings unless the user explicitly asks.",
      };
    }
    if (agentCapability && SHELL_TOOLS.has(event.toolName)) {
      const command = (event.input as Record<string, unknown> | undefined)?.command;
      if (isPlainLokalBotCLICommand(command)) {
        process.env.LOKALBOT_AGENT_CAPABILITY = agentCapability;
      } else {
        delete process.env.LOKALBOT_AGENT_CAPABILITY;
      }
    }
    return undefined;
  });

  pi.on("tool_result", () => {
    delete process.env.LOKALBOT_AGENT_CAPABILITY;
  });

  pi.on("tool_execution_end", () => {
    delete process.env.LOKALBOT_AGENT_CAPABILITY;
  });

  pi.on("before_agent_start", (event) => {
    event.systemPromptOptions.sections.environment = environmentSection(
      new Date(), process.env.LOKALBOT_AGENT_WORKSPACE_KIND, model, endpoint, loopback, servedBy);
  });
}

export function environmentSection(
  now: Date,
  workspaceKind: string | undefined,
  model: string,
  endpoint: URL,
  local: boolean,
  servedBy?: string,
): string {
  const day = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map((part) => String(part).padStart(2, "0")).join("-");
  const weekday = now.toLocaleDateString("en-US", { weekday: "long" });
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const lines = [`Today is ${weekday}, ${day} (${zone}). Run \`date\` for the exact time.`];
  if (workspaceKind === "agent-workspace") {
    lines.push("The working folder is the Agent Workspace, a folder LokalBot keeps for these tasks. The user's own documents are elsewhere.");
  } else if (workspaceKind === "chosen-folder") {
    lines.push("The working folder is one the user chose for this task.");
  }
  const server = servedBy ? `by ${servedBy}` : local ? "on this computer" : `by ${endpoint.host}`;
  lines.push(`You run on the model ${model}, served ${server}.`);
  return lines.join("\n");
}

export function inferenceFetchForOrigin(endpoint: URL, implementation = globalThis.fetch) {
  if (!["http:", "https:"].includes(endpoint.protocol) || endpoint.username || endpoint.password) {
    throw new Error("Agent inference requires an HTTP(S) endpoint without URL credentials");
  }
  const approvedOrigin = endpoint.origin;
  return async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    if (url.origin !== approvedOrigin || url.username || url.password) {
      throw new Error("Agent inference request left the task's approved origin");
    }
    return implementation(input, { ...init, redirect: "error" });
  };
}

export function providerAPI(value: string | undefined): ProviderAPI {
  if (value === undefined || value === "") return "openai-completions";
  if (!(PROVIDER_APIS as readonly string[]).includes(value)) {
    throw new Error("Invalid model API in the LokalBot launch configuration");
  }
  return value as ProviderAPI;
}

export function reasoningDialect(value: string | undefined): ReasoningDialect {
  if (value === undefined || value === "") return "generic";
  if (!(REASONING_DIALECTS as readonly string[]).includes(value)) {
    throw new Error("Invalid reasoning dialect in the LokalBot launch configuration");
  }
  return value as ReasoningDialect;
}

export function readReasoningPreference(
  path: string | undefined,
  defaults: { defaultOff?: boolean; effortTemplate?: boolean } = {},
): { level: ReasoningLevel; defaultOff: boolean; effortTemplate: boolean } {
  const automatic = {
    level: "automatic" as ReasoningLevel,
    defaultOff: defaults.defaultOff === true,
    effortTemplate: defaults.effortTemplate === true,
  };
  if (!path) return automatic;
  try {
    const file = JSON.parse(readFileSync(path, "utf8")) as {
      level?: unknown; defaultOff?: unknown; effortTemplate?: unknown;
    };
    if (!(REASONING_LEVELS as readonly unknown[]).includes(file.level)) return automatic;
    return {
      level: file.level as ReasoningLevel,
      defaultOff: typeof file.defaultOff === "boolean" ? file.defaultOff : automatic.defaultOff,
      effortTemplate: typeof file.effortTemplate === "boolean" ? file.effortTemplate : automatic.effortTemplate,
    };
  } catch {
    return automatic;
  }
}

function isDefaultThinkingOffLlamaModel(model: string): boolean {
  return /^qwen3\.5-(?:2b|4b)-lokalbot-v\d+$/i.test(model.trim());
}

function isGlimmerEffortModel(model: string): boolean {
  return /glimmer/i.test(model.trim());
}

export function applyReasoningLevel(
  payload: Record<string, unknown>,
  level: ReasoningLevel,
  dialect: ReasoningDialect,
  model: string,
  defaultOff = false,
  effortTemplate = false,
): Record<string, unknown> {
  const isDefaultOff = defaultOff || isDefaultThinkingOffLlamaModel(model);
  if (level === "automatic") {
    if (dialect !== "llama-server" || !isDefaultOff) return payload;
    const kwargs = (payload.chat_template_kwargs ?? {}) as Record<string, unknown>;
    return { ...payload, chat_template_kwargs: { ...kwargs, enable_thinking: false } };
  }
  const effort = level === "off" ? "none" : level;
  switch (dialect) {
    case "llama-server": {
      const glimmer = effortTemplate && isGlimmerEffortModel(model);
      const effectiveLevel: Exclude<ReasoningLevel, "automatic"> = glimmer
        ? (level === "off" || level === "minimal" ? "low" : level === "max" ? "xhigh" : level)
        : level;
      const effectiveEffort = effectiveLevel === "off" ? "none" : effectiveLevel;
      const ceiling = payload.max_tokens ?? payload.max_completion_tokens;
      const budget = typeof ceiling === "number"
        ? Math.min(THINKING_BUDGETS[effectiveLevel], Math.floor(ceiling / 2))
        : THINKING_BUDGETS[effectiveLevel];
      const shaped: Record<string, unknown> = { ...payload, thinking_budget_tokens: budget };
      const kwargs = (payload.chat_template_kwargs ?? {}) as Record<string, unknown>;
      if (budget === 0 && !glimmer) {
        shaped.chat_template_kwargs = { ...kwargs, enable_thinking: false };
      } else if (isDefaultOff) {
        shaped.chat_template_kwargs = { ...kwargs, enable_thinking: true };
      }
      if (effortTemplate) {
        const shapedKwargs = (shaped.chat_template_kwargs ?? {}) as Record<string, unknown>;
        shaped.chat_template_kwargs = { ...shapedKwargs, reasoning_effort: effectiveEffort };
      }
      return shaped;
    }
    case "openai":
      return /^(o1|o3|o4|gpt-5|gpt-6)/i.test(model) ? { ...payload, reasoning_effort: effort } : payload;
    case "openrouter":
      return { ...payload, reasoning: { effort } };
    case "ollama":
      return level === "off" || /gpt-oss/i.test(model) ? { ...payload, reasoning_effort: effort } : payload;
    case "generic":
      return { ...payload, reasoning_effort: effort };
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function openRouterDataCollection(value: string | undefined): "deny" | "allow" {
  return value === "allow" ? "allow" : "deny";
}

export function readOpenRouterDataCollection(
  path: string | undefined,
  fallback: "deny" | "allow",
): "deny" | "allow" {
  if (!path) return fallback;
  try {
    const file = JSON.parse(readFileSync(path, "utf8")) as {
      openRouterDataCollection?: unknown;
    };
    return openRouterDataCollection(
      typeof file.openRouterDataCollection === "string"
        ? file.openRouterDataCollection
        : undefined,
    );
  } catch {
    return "deny";
  }
}

export function applyOpenRouterDataPolicy(
  payload: Record<string, unknown>,
  dialect: ReasoningDialect,
  dataCollection: "deny" | "allow",
): Record<string, unknown> {
  if (dialect !== "openrouter") return payload;
  const provider = isRecord(payload.provider) ? payload.provider : {};
  return { ...payload, provider: { ...provider, data_collection: dataCollection } };
}

export function parseRequestOverrides(raw: string | undefined): Record<string, unknown> {
  if (!raw) return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!isRecord(parsed)) return {};
    const safe: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (key === "__proto__" || key === "constructor" || key === "prototype") continue;
      if (typeof value === "number" && Number.isFinite(value)) {
        safe[key] = value;
      }
    }
    return safe;
  } catch {
    return {};
  }
}

export function applyRequestOverrides(
  payload: Record<string, unknown>,
  dialect: ReasoningDialect,
  overrides: Record<string, unknown>,
): Record<string, unknown> {
  if (dialect !== "llama-server" || Object.keys(overrides).length === 0) return payload;
  return { ...payload, ...overrides };
}

export function applyResponsesReasoningLevel(
  payload: Record<string, unknown>,
  level: ReasoningLevel,
): Record<string, unknown> {
  if (level === "automatic") return payload;
  const reasoning = (payload.reasoning ?? {}) as Record<string, unknown>;
  return { ...payload, reasoning: { ...reasoning, effort: level === "off" ? "none" : level } };
}

export function retryRejectedReasoning(
  implementation: typeof globalThis.fetch,
  shapeRetry?: (body: Record<string, unknown>) => Record<string, unknown>,
) {
  return async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const response = await implementation(input, init);
    if ((response.status !== 400 && response.status !== 422) || typeof init?.body !== "string") {
      return response;
    }
    let body: Record<string, unknown>;
    try {
      body = JSON.parse(init.body) as Record<string, unknown>;
    } catch {
      return response;
    }
    const nested = body.reasoning as Record<string, unknown> | undefined;
    const effort = body.reasoning_effort ?? nested?.effort;
    if (typeof effort !== "string") return response;
    if (!/reasoning/i.test(await response.clone().text())) return response;
    let retried: Record<string, unknown> = { ...body };
    if (effort === "none") {
      if (body.reasoning_effort !== undefined) retried.reasoning_effort = "low";
      else retried.reasoning = { ...nested, effort: "low" };
    } else {
      delete retried.reasoning_effort;
      delete retried.reasoning;
    }
    if (shapeRetry) retried = shapeRetry(retried);
    return implementation(input, { ...init, body: JSON.stringify(retried) });
  };
}

function isIPv4Loopback(hostname: string): boolean {
  const octets = hostname.split(".");
  return octets.length === 4
    && octets.every((octet) => /^\d{1,3}$/.test(octet) && Number(octet) <= 255)
    && Number(octets[0]) === 127;
}

function normalizeWindowsShellPath(filePath: string): string {
  if (!filePath.startsWith("/") || filePath.startsWith("//") || filePath.includes("\\")) return filePath;
  const match = filePath.match(/^\/(?:mnt\/|cygdrive\/)?([a-z])(?:\/(.*))?$/i);
  if (!match) return filePath;
  const suffix = match[2]?.replaceAll("/", "\\");
  return `${match[1].toUpperCase()}:\\${suffix ?? ""}`;
}

function normalizeToolPath(input: string, forTool: boolean): string {
  let normalized = input;
  if (forTool) {
    normalized = normalized.replace(UNICODE_SPACES, " ");
    if (normalized.startsWith("@")) normalized = normalized.slice(1);
  }
  if (WINDOWS) normalized = normalizeWindowsShellPath(normalized);
  const home = homedir();
  if (normalized === "~") return home;
  if (normalized.startsWith("~/") || (WINDOWS && normalized.startsWith("~\\"))) {
    return join(home, normalized.slice(2));
  }
  if (/^file:\/\//.test(normalized)) return fileURLToPath(normalized);
  return normalized;
}

export function resolveToCwd(path: string, cwd: string): string {
  const normalized = normalizeToolPath(path, true);
  return isAbsolute(normalized)
    ? resolve(normalized)
    : resolve(normalizeToolPath(cwd, false), normalized);
}

export function resolveReadPath(path: string, cwd: string): string {
  const resolved = resolveToCwd(path, cwd);
  if (existsSync(resolved)) return resolved;
  const amPm = resolved.replace(/ (AM|PM)\./gi, "\u202F$1.");
  if (amPm !== resolved && existsSync(amPm)) return amPm;
  const nfd = resolved.normalize("NFD");
  if (nfd !== resolved && existsSync(nfd)) return nfd;
  const curly = resolved.replace(/'/g, "\u2019");
  if (curly !== resolved && existsSync(curly)) return curly;
  const nfdCurly = nfd.replace(/'/g, "\u2019");
  if (nfdCurly !== resolved && existsSync(nfdCurly)) return nfdCurly;
  return resolved;
}

function requestedPath(value: unknown, toolName: string, cwd: string): string | undefined {
  if (typeof value !== "string" || !value || value.includes("\0")) return undefined;
  try {
    return toolName === "read" ? resolveReadPath(value, cwd) : resolveToCwd(value, cwd);
  } catch {
    return undefined;
  }
}

function entryState(path: string): "exists" | "missing" | "error" {
  try {
    lstatSync(path);
    return "exists";
  } catch (error) {
    return (error as NodeJS.ErrnoException)?.code === "ENOENT" ? "missing" : "error";
  }
}

function canonicalize(requested: string): string | undefined {
  const normalized = resolve(requested);
  try {
    return realpathSync(normalized);
  } catch {
    let ancestor = normalized;
    const suffix: string[] = [];
    while (true) {
      const state = entryState(ancestor);
      if (state === "exists") break;
      if (state === "error") return undefined;
      const parent = dirname(ancestor);
      if (parent === ancestor) return undefined;
      suffix.unshift(basename(ancestor));
      ancestor = parent;
    }
    try {
      return resolve(realpathSync(ancestor), ...suffix);
    } catch {
      return undefined;
    }
  }
}

function approvalPath(
  value: unknown,
  toolName: string,
  cwd: string,
  protectedRoots: string[],
): string | undefined {
  const requested = requestedPath(value, toolName, cwd);
  if (requested === undefined) return undefined;
  const canonical = canonicalize(requested);
  if (canonical === undefined) return undefined;
  const workspaceRoot = canonicalize(process.cwd());
  if (workspaceRoot === undefined) return undefined;
  if (
    isSensitiveWorkspacePath(requested, workspaceRoot)
    && !isSensitiveWorkspacePath(canonical, workspaceRoot)
    && !protectedRoots.some((root) => isInside(canonical, root))
  ) {
    return requested;
  }
  return canonical;
}

function isInside(path: string, root: string): boolean {
  const child = relative(root, path);
  return child === "" || (child !== ".." && !child.startsWith(`..${sep}`) && !isAbsolute(child));
}

function privateRoots(): string[] {
  const value: unknown = JSON.parse(process.env.LOKALBOT_AGENT_PRIVATE_ROOTS ?? "[]");
  if (!Array.isArray(value) || value.some((root) => typeof root !== "string" || !isAbsolute(root))) {
    throw new Error("Invalid private-library roots in the LokalBot launch configuration");
  }
  return value.map((root) => {
    const path = canonicalize(resolve(root));
    if (!path) throw new Error("Could not resolve a private-library root");
    return path;
  });
}

function requiresApproval(toolName: string, input: unknown, protectedRoots: string[], cwd: string): boolean {
  if (toolName !== "read") return true;
  const args = (input ?? {}) as Record<string, unknown>;
  const requested = requestedPath(args.path ?? args.file_path, "read", cwd);
  const path = requested === undefined ? undefined : canonicalize(requested);
  const workspaceRoot = canonicalize(process.cwd());
  return !path || !workspaceRoot || protectedRoots.some((root) => isInside(path, root))
    || !isInside(path, workspaceRoot)
    || isSensitiveWorkspacePath(path, workspaceRoot)
    || (requested !== undefined && isSensitiveWorkspacePath(requested, workspaceRoot));
}

function argumentsText(input: unknown): string | undefined {
  try {
    return JSON.stringify(input ?? {}, null, 2);
  } catch {
    return undefined;
  }
}

function boundedText(value: unknown): { text: string; truncated: boolean } {
  const text = String(value ?? "");
  if (text.length <= MAX_APPROVAL_TEXT) return { text, truncated: false };
  return { text: text.slice(0, MAX_APPROVAL_TEXT), truncated: true };
}

function approvalPayload(
  toolName: string,
  input: unknown,
  cwd: string,
  protectedRoots: string[],
): Record<string, unknown> {
  const args = (input ?? {}) as Record<string, unknown>;
  const payload: Record<string, unknown> = {
    tool: toolName,
    workspace: process.cwd(),
    truncated: false,
  };

  switch (toolName) {
    case "bash":
    case "powershell": {
      const bounded = boundedText(args.command ?? args.cmd ?? JSON.stringify(args));
      payload.command = bounded.text;
      payload.truncated = bounded.truncated;
      break;
    }
    case "write": {
      payload.path = approvalPath(args.path ?? args.file_path, toolName, cwd, protectedRoots);
      const bounded = boundedText(args.content);
      payload.content = bounded.text;
      payload.truncated = bounded.truncated;
      break;
    }
    case "edit": {
      let wasTruncated = false;
      const edits = Array.isArray(args.edits)
        ? args.edits.map((value) => {
            const edit = (value ?? {}) as Record<string, unknown>;
            const oldText = boundedText(edit.oldText ?? edit.old_text);
            const newText = boundedText(edit.newText ?? edit.new_text);
            wasTruncated ||= oldText.truncated || newText.truncated;
            return {
              oldText: oldText.text,
              newText: newText.text,
            };
          })
        : [];
      payload.path = approvalPath(args.path ?? args.file_path, toolName, cwd, protectedRoots);
      payload.edits = edits.slice(0, 100);
      payload.truncated = wasTruncated || edits.length > 100;
      break;
    }
    case "read": {
      payload.path = approvalPath(args.path ?? args.file_path, toolName, cwd, protectedRoots);
      break;
    }
    default:
      payload.arguments = argumentsText(input);
  }
  return payload;
}
