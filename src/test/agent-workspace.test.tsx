import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PRODUCT_NAME } from "../lib/branding";
import {
  AGENT_DELETE_SESSION_EVENT,
  AGENT_NEW_SESSION_EVENT,
  AGENT_NEW_SESSION_PENDING_KEY,
  AGENT_SESSIONS_CHANGED_EVENT,
  AgentWorkspace,
  HERO_GREETINGS,
  SkillsToolsPanel,
  resetAgentSessionContinuity,
  studioMediaImagePaths,
  type AgentSessionsChangedDetail,
} from "../components/agent/AgentWorkspace";
import {
  ANONYMOUS_MODEL_DESCRIPTION,
  PRIVATE_MODEL_DESCRIPTION,
  PROVIDER_MODEL_SETTINGS_CHANGED_EVENT,
} from "../lib/model-privacy";
import { AGENT_SESSION_STATUS_EVENT, type AgentSessionStatusDetail } from "../lib/agent-events";
import { HermesGatewayError } from "../lib/hermes-gateway";
import { classifyHermesEvent } from "../lib/hermes-control-plane";
import { hermesArtifactStore } from "../lib/hermes-artifact-store";
import { hermesTraceBuffer } from "../lib/hermes-trace-buffer";
import { pendingActionStore } from "../lib/hermes-pending-actions";
import { openAssistants } from "../components/assistants/AssistantLauncher";
import { handOffMeetingTask } from "../lib/code/meeting-task";

// The panel's bodies have suites of their own (assistants, portable
// conversations); here they only need to say which one is showing.
vi.mock("../components/assistants/AssistantsDialog", () => ({
  AssistantsDialog: () => null,
  AssistantsPanelView: ({ initialTaskId }: { initialTaskId?: string }) => (
    <p>Assistant library {initialTaskId ?? "home"}</p>
  ),
}));
vi.mock("../components/agent/PortableConversations", () => ({
  PortableConversations: () => <p>Synced conversations</p>,
}));

// The hero greeting cycles per visit, so tests match any entry in the pool.
const HERO_GREETING = new RegExp(
  `^(?:${HERO_GREETINGS.map((greeting) => greeting.replace("?", "\\?")).join("|")})$`,
);

const mocks = vi.hoisted(() => ({
  projectCommand: vi.fn(async (..._args: unknown[]): Promise<unknown> => null),
  cancelAgentTask: vi.fn(),
  councilBindSession: vi.fn(),
  councilCycleForSession: vi.fn(),
  councilCycles: vi.fn(),
  councilConvene: vi.fn(),
  councilCycle: vi.fn(),
  councilPlan: vi.fn(),
  createAgentTask: vi.fn(),
  ensureHermesBridgeSession: vi.fn(),
  generateImage: vi.fn(),
  getAgentTask: vi.fn(),
  getHermesBridgeSkill: vi.fn(),
  hermesBridgeFilesystemSnapshot: vi.fn(),
  hermesBridgeFilePreview: vi.fn(),
  hermesBridgeImageForModel: vi.fn(),
  hermesBridgeFileText: vi.fn(),
  hermesBridgeMessagingPlatforms: vi.fn(),
  hermesBridgeSkills: vi.fn(),
  hermesBridgeStatus: vi.fn(),
  hermesBridgeToolsets: vi.fn(),
  importHermesBridgeFile: vi.fn(),
  importHermesBridgeFileBytes: vi.fn(),
  listVeniceModels: vi.fn(),
  listAgentTasks: vi.fn(),
  downloadHermesBridgeFile: vi.fn(),
  saveHermesBridgeFile: vi.fn(),
  saveDialog: vi.fn(),
  openDialog: vi.fn(),
  validateAgentWorkingDir: vi.fn(),
  revealAgentWorkingDir: vi.fn(),
  carpeDiemOpenDashboard: vi.fn(),
  setVeniceModel: vi.fn(),
  providerModelSettings: vi.fn(),
  retryAgentTask: vi.fn(),
  saveAgentAssistantMessage: vi.fn(),
  saveAgentHermesSession: vi.fn(),
  sendAgentMessage: vi.fn(),
  startHermesBridge: vi.fn(),
  submitIssueReport: vi.fn(),
  suggestAgentSessionTitle: vi.fn(),
  explainAgentApproval: vi.fn(),
  toggleHermesBridgeSkill: vi.fn(),
  toggleHermesBridgeToolset: vi.fn(),
  updateHermesBridgeMessagingPlatform: vi.fn(),
  deleteHermesSession: vi.fn(),
  listHermesSessionMessages: vi.fn(),
  hermesAgentCliAccess: vi.fn(),
  hermesQuarantineNotice: vi.fn(async () => null),
  dismissHermesQuarantineNotice: vi.fn(async () => undefined),
  setHermesAgentCliAccess: vi.fn(),
  listHermesSessions: vi.fn(),
  gatewayRequest: vi.fn(),
  gatewayEventHandlers: new Set<(event: Record<string, unknown>) => void>(),
  // Captured so a test can simulate an unexpected socket drop and assert the
  // recovery it triggers.
  gatewayCloseHandlers: new Set<() => void>(),
  gatewayInstances: [] as Array<{
    connect: ReturnType<typeof vi.fn>;
    close: ReturnType<typeof vi.fn>;
  }>,
  eventHandlers: new Map<string, (event: { payload?: { paths?: string[] } }) => void>(),
  listen: vi.fn(
    async (eventName: string, handler: (event: { payload?: { paths?: string[] } }) => void) => {
      mocks.eventHandlers.set(eventName, handler);
      return () => mocks.eventHandlers.delete(eventName);
    },
  ),
}));

vi.mock("../lib/tauri", () => ({
  // The pending skill-writes tray loads through the Rust bridge via this named
  // `invoke`. A quiet stub keeps these workspace tests off that path.
  invoke: vi.fn(async () => []),
  cancelAgentTask: mocks.cancelAgentTask,
  createAgentTask: mocks.createAgentTask,
  ensureHermesBridgeSession: mocks.ensureHermesBridgeSession,
  generateImage: mocks.generateImage,
  getAgentTask: mocks.getAgentTask,
  getHermesBridgeSkill: mocks.getHermesBridgeSkill,
  hermesBridgeFilesystemSnapshot: mocks.hermesBridgeFilesystemSnapshot,
  hermesBridgeFilePreview: mocks.hermesBridgeFilePreview,
  hermesBridgeImageForModel: mocks.hermesBridgeImageForModel,
  hermesBridgeFileText: mocks.hermesBridgeFileText,
  hermesBridgeMessagingPlatforms: mocks.hermesBridgeMessagingPlatforms,
  hermesAgentCliAccess: mocks.hermesAgentCliAccess,
  hermesQuarantineNotice: vi.fn(async () => null),
  dismissHermesQuarantineNotice: vi.fn(async () => undefined),
  hermesBridgeSkills: mocks.hermesBridgeSkills,
  hermesBridgeStatus: mocks.hermesBridgeStatus,
  hermesBridgeToolsets: mocks.hermesBridgeToolsets,
  importHermesBridgeFile: mocks.importHermesBridgeFile,
  importHermesBridgeFileBytes: mocks.importHermesBridgeFileBytes,
  listVeniceModels: mocks.listVeniceModels,
  listAgentTasks: mocks.listAgentTasks,
  downloadHermesBridgeFile: mocks.downloadHermesBridgeFile,
  saveHermesBridgeFile: mocks.saveHermesBridgeFile,
  carpeDiemOpenDashboard: mocks.carpeDiemOpenDashboard,
  providerModelSettings: mocks.providerModelSettings,
  retryAgentTask: mocks.retryAgentTask,
  revealAgentWorkingDir: mocks.revealAgentWorkingDir,
  validateAgentWorkingDir: mocks.validateAgentWorkingDir,
  setHermesAgentCliAccess: mocks.setHermesAgentCliAccess,
  setVeniceModel: mocks.setVeniceModel,
  saveAgentAssistantMessage: mocks.saveAgentAssistantMessage,
  saveAgentHermesSession: mocks.saveAgentHermesSession,
  sendAgentMessage: mocks.sendAgentMessage,
  startHermesBridge: mocks.startHermesBridge,
  submitIssueReport: mocks.submitIssueReport,
  suggestAgentSessionTitle: mocks.suggestAgentSessionTitle,
  explainAgentApproval: mocks.explainAgentApproval,
  toggleHermesBridgeSkill: mocks.toggleHermesBridgeSkill,
  toggleHermesBridgeToolset: mocks.toggleHermesBridgeToolset,
  updateHermesBridgeMessagingPlatform: mocks.updateHermesBridgeMessagingPlatform,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mocks.listen,
}));

// A council sitting prices its plan on mount. Only that one call is stubbed:
// what this suite checks is that `/council` reaches the screen at all, not how
// the council deliberates (see council-sitting.test.tsx for that).
vi.mock("../lib/council", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/council")>()),
  councilPlan: (...args: unknown[]) => mocks.councilPlan(...(args as [])),
  councilConvene: (...args: unknown[]) => mocks.councilConvene(...(args as [])),
  councilCycle: (...args: unknown[]) => mocks.councilCycle(...(args as [])),
  councilCycles: (...args: unknown[]) => mocks.councilCycles(...(args as [])),
  councilCycleForSession: (...args: unknown[]) => mocks.councilCycleForSession(...(args as [])),
  councilDrafts: () => Promise.resolve([]),
  councilBindSession: (...args: unknown[]) => mocks.councilBindSession(...(args as [])),
}));

vi.mock("../lib/code/project-commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/code/project-commands")>()),
  projectCommandSubmission: (...args: unknown[]) => mocks.projectCommand(...args),
}));

// jsdom has no Tauri IPC: the artifact download flow opens a native save
// dialog first, so `save` resolves to a destination path (configurable per
// test) and `open` quietly declines.
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: mocks.openDialog,
  save: mocks.saveDialog,
}));

vi.mock("../lib/hermes-adapter", async (importOriginal) => ({
  // Spread the real module so the pure scheduled-run helpers
  // (isScheduledRunPreamble/stripScheduledRunPreamble) are present for the
  // chat runtime; only the network-touching calls are overridden.
  ...(await importOriginal<typeof import("../lib/hermes-adapter")>()),
  deleteHermesSession: mocks.deleteHermesSession,
  listHermesSessionMessages: mocks.listHermesSessionMessages,
  listHermesSessions: mocks.listHermesSessions,
  sessionTimestamp: (session: { last_active?: string; started_at?: string }) =>
    session.last_active ?? session.started_at ?? "",
  titleFromPrompt: (prompt: string) => prompt.trim() || "Untitled session",
}));

vi.mock("../lib/hermes-gateway", async (importOriginal) => ({
  // Real HermesGatewayError / isSessionBusyError — only the client is faked.
  ...(await importOriginal<typeof import("../lib/hermes-gateway")>()),
  HermesGatewayClient: class {
    constructor() {
      mocks.gatewayInstances.push(this as unknown as (typeof mocks.gatewayInstances)[number]);
    }
    connect = vi.fn();
    close = vi.fn();
    onEvent = vi.fn((handler: (event: Record<string, unknown>) => void) => {
      mocks.gatewayEventHandlers.add(handler);
      return () => mocks.gatewayEventHandlers.delete(handler);
    });
    onClose = vi.fn((handler: () => void) => {
      mocks.gatewayCloseHandlers.add(handler);
      return () => mocks.gatewayCloseHandlers.delete(handler);
    });
    request = mocks.gatewayRequest;
  },
}));

const existingTask = {
  id: "task-1",
  title: "Existing task",
  prompt: "Existing task",
  status: "completed",
  progressSummary: "",
  createdAt: "2026-06-04T12:00:00Z",
  updatedAt: "2026-06-04T12:00:00Z",
  messages: [],
  toolEvents: [],
};

const existingSession = {
  id: "session-1",
  title: "Existing session",
  preview: "Existing preview",
  last_active: "2026-06-04T12:00:00Z",
};

function mockGlmCapabilities(capabilities: string[]) {
  mocks.listVeniceModels.mockResolvedValue({
    mode: "generation",
    modelType: "text",
    selectedModel: "zai-org-glm-5-2",
    models: [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities,
      },
      {
        provider: "venice",
        id: "kimi-k2-6",
        name: "Kimi K2.6",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: [],
      },
    ],
  });
}

/**
 * Holds every Hermes transcript read until the test answers. The diagnosis
 * refresh a finished report turn queues fires 300 ms later on a real timer;
 * on a loaded machine it used to complete before the test clicked Send
 * report, so the "Sending" state and the wait on the refresh went unseen.
 * Reads made before `answer` stay pending unless `releaseHeld` is set;
 * reads made after it get the messages at once.
 */
function holdSessionMessageReads() {
  const held: Array<(messages: unknown[]) => void> = [];
  let answered: unknown[] | undefined;
  mocks.listHermesSessionMessages.mockImplementation(() =>
    answered
      ? Promise.resolve(answered)
      : new Promise((resolve) => {
          held.push(resolve);
        }),
  );
  return {
    heldCount: () => held.length,
    async answer(messages: unknown[], options: { releaseHeld: boolean }) {
      answered = messages;
      if (options.releaseHeld) {
        await act(async () => {
          for (const resolve of held.splice(0)) resolve(messages);
        });
      }
    },
  };
}

describe("AgentWorkspace", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.gatewayEventHandlers.clear();
    mocks.gatewayCloseHandlers.clear();
    mocks.gatewayInstances.length = 0;
    // Auto-cleanup unmounts the workspace after each test, which snapshots
    // any still-working session for the next mount — across tests that would
    // leak one test's mid-run session into the next.
    resetAgentSessionContinuity();
    // Feature 14: the artifact store is a process-wide singleton; drop the
    // session rows these tests touch so one test's artifacts don't leak into
    // the next.
    for (const id of ["session-1", "session-2", "runtime-session-1", "runtime-session-2"]) {
      hermesArtifactStore.clearSession(id);
    }
    // Feature 04: the pending-action store is the same kind of process-wide
    // singleton. Clear these tests' session ids so a prior test's "Needs you"
    // rows (now keyed by the durable stored id) don't leak into the next.
    for (const id of ["session-1", "session-2", "runtime-session-1", "runtime-session-2"]) {
      pendingActionStore.resolveSession(id);
    }
    window.sessionStorage.clear();
    window.localStorage.clear();
    mocks.listAgentTasks.mockResolvedValue({ items: [existingTask] });
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "zai-org-glm-5-2",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: [
        {
          provider: "venice",
          id: "zai-org-glm-5-2",
          name: "GLM 5.2",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "kimi-k2-6",
          name: "Kimi K2.6",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: [],
        },
      ],
    });
    mocks.getAgentTask.mockResolvedValue(existingTask);
    mocks.hermesBridgeStatus.mockResolvedValue({
      running: true,
      connection: { port: 61234, wsUrl: "ws://127.0.0.1:61234" },
    });
    // Mirrors the backend: starting a mode yields a status that contains
    // that mode's connection (alongside any other live mode).
    mocks.startHermesBridge.mockImplementation(
      async (options?: { fullMode?: boolean; workingDir?: string | null }) => {
        const connection = {
          port: 61234,
          wsUrl: "ws://127.0.0.1:61234",
          fullMode: Boolean(options?.fullMode),
          workingDir: options?.workingDir ?? null,
        };
        return { running: true, connection, connections: [connection] };
      },
    );
    mocks.openDialog.mockResolvedValue(null);
    mocks.revealAgentWorkingDir.mockResolvedValue(undefined);
    // No stranded sitting unless a case says so: the workspace asks on
    // mount, and an unmocked answer would reject inside that effect.
    mocks.councilCycles.mockResolvedValue([]);
    mocks.councilCycleForSession.mockResolvedValue(null);
    mocks.listHermesSessions.mockResolvedValue([existingSession]);
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.hermesAgentCliAccess.mockResolvedValue({ enabled: false });
    mocks.hermesBridgeSkills.mockResolvedValue([]);
    mocks.getHermesBridgeSkill.mockImplementation(async (name: string) => ({
      name,
      relativePath: `${name}/SKILL.md`,
      content: `# ${name}\n\nUse ${name}.`,
    }));
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({ roots: [] });
    // Mirrors the Rust image_preview_data_url: an image path yields a
    // data url, anything else null. Feature 19's structured image attach reads
    // the bytes through this command at attach time.
    mocks.hermesBridgeFilePreview.mockImplementation(async (path: string) =>
      /\.(png|jpe?g|gif|webp|tiff?)$/i.test(path) ? "data:image/png;base64,cHJldmlldw==" : null,
    );
    // Mirrors the Rust hermes_bridge_image_for_model: same data url, but sized
    // for the request. This is what the ATTACH path reads (the preview command
    // above stays byte-faithful for thumbnails).
    mocks.hermesBridgeImageForModel.mockImplementation(async (path: string) =>
      /\.(png|jpe?g|gif|webp|tiff?)$/i.test(path) ? "data:image/png;base64,cHJldmlldw==" : null,
    );
    mocks.hermesBridgeFileText.mockResolvedValue(null);
    mocks.importHermesBridgeFile.mockImplementation(async (path: string) => ({
      name: path.split("/").pop() ?? "attachment",
      path: `/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/${path.split("/").pop() ?? "attachment"}`,
      rootLabel: "Workspace",
      size: 1234,
      previewDataUrl: path.endsWith(".png") ? "data:image/png;base64,preview" : null,
    }));
    mocks.importHermesBridgeFileBytes.mockImplementation(async (name: string) => ({
      name,
      path: `/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/${name}`,
      rootLabel: "Workspace",
      size: 5,
      previewDataUrl: null,
    }));
    mocks.downloadHermesBridgeFile.mockResolvedValue("/Users/alex/Downloads/sample.pdf");
    mocks.saveDialog.mockResolvedValue("/Users/alex/Downloads/sample.pdf");
    mocks.saveHermesBridgeFile.mockResolvedValue(undefined);
    mocks.ensureHermesBridgeSession.mockResolvedValue({});
    mocks.deleteHermesSession.mockResolvedValue(undefined);
    mocks.suggestAgentSessionTitle.mockResolvedValue({
      title: "Summarize Current Page",
    });
    mocks.explainAgentApproval.mockResolvedValue({
      explanation: "This deletes the build folder, then rebuilds the project from scratch.",
    });
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });
  });

  it("lets users cancel a clean skill editor without making changes", async () => {
    const user = userEvent.setup();

    render(
      <SkillsToolsPanel
        loading={false}
        query=""
        saving={null}
        skills={[
          {
            name: "editing-skill",
            description: "Drafts responses.",
            category: "Writing",
            enabled: true,
          },
        ]}
        toolsets={[]}
        onQueryChange={vi.fn()}
        onRefresh={vi.fn()}
        onToggleSkill={vi.fn()}
        onToggleToolset={vi.fn()}
        onOpenSkill={async (skill) => ({
          name: skill.name,
          relativePath: `${skill.name}/SKILL.md`,
          content: "# Editing skill\n\nDo the work.",
        })}
        onSaveSkill={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: /editing-skill/i }));
    const editor = await screen.findByRole("textbox", {
      name: "editing-skill skill Markdown",
    });
    expect(editor).toHaveValue("# Editing skill\n\nDo the work.");

    const cancel = screen.getByRole("button", { name: "Cancel" });
    expect(cancel).toBeEnabled();
    await user.click(cancel);

    expect(
      screen.queryByRole("textbox", {
        name: "editing-skill skill Markdown",
      }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Skills and tools" })).toBeInTheDocument();
  });

  it("keeps skill editor cancel disabled while the document loads", async () => {
    const user = userEvent.setup();

    render(
      <SkillsToolsPanel
        loading={false}
        query=""
        saving={null}
        skills={[
          {
            name: "editing-skill",
            description: "Drafts responses.",
            category: "Writing",
            enabled: true,
          },
        ]}
        toolsets={[]}
        onQueryChange={vi.fn()}
        onRefresh={vi.fn()}
        onToggleSkill={vi.fn()}
        onToggleToolset={vi.fn()}
        onOpenSkill={() => new Promise<never>(() => undefined)}
        onSaveSkill={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: /editing-skill/i }));

    expect(await screen.findByRole("button", { name: "Cancel" })).toBeDisabled();
  });

  it("confirms before canceling dirty skill edits", async () => {
    const user = userEvent.setup();

    render(
      <SkillsToolsPanel
        loading={false}
        query=""
        saving={null}
        skills={[
          {
            name: "editing-skill",
            description: "Drafts responses.",
            category: "Writing",
            enabled: true,
          },
        ]}
        toolsets={[]}
        onQueryChange={vi.fn()}
        onRefresh={vi.fn()}
        onToggleSkill={vi.fn()}
        onToggleToolset={vi.fn()}
        onOpenSkill={async (skill) => ({
          name: skill.name,
          relativePath: `${skill.name}/SKILL.md`,
          content: "# Editing skill\n\nDo the work.",
        })}
        onSaveSkill={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: /editing-skill/i }));
    const editor = await screen.findByRole("textbox", {
      name: "editing-skill skill Markdown",
    });
    await user.type(editor, "\nAdd more detail.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    const dialog = await screen.findByRole("dialog", {
      name: "Discard skill edits?",
    });
    expect(
      screen.getByRole("textbox", {
        name: "editing-skill skill Markdown",
      }),
    ).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Discard skill edits?" })).not.toBeInTheDocument();
    expect(
      screen.getByRole("textbox", {
        name: "editing-skill skill Markdown",
      }),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    const confirmDialog = await screen.findByRole("dialog", {
      name: "Discard skill edits?",
    });
    await user.click(within(confirmDialog).getByRole("button", { name: "Discard" }));

    await waitFor(() =>
      expect(
        screen.queryByRole("textbox", {
          name: "editing-skill skill Markdown",
        }),
      ).not.toBeInTheDocument(),
    );
  });

  it("honors a pending New Session request instead of selecting existing work", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await waitFor(() => expect(mocks.listHermesSessions).toHaveBeenCalled());
    expect(screen.queryByText("Existing session")).toBeNull();
    expect(screen.queryByText("Existing task")).toBeNull();
    expect(window.sessionStorage.getItem(AGENT_NEW_SESSION_PENDING_KEY)).toBeNull();
  });

  it("keeps retrying startup session loads until the API is ready", async () => {
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    const startupError = new Error(
      "error sending request for url (http://127.0.0.1:65144/api/sessions?limit=100&offset=0&archived=exclude&min_messages=1&order=recent)",
    );
    mocks.listHermesSessions
      .mockRejectedValueOnce(startupError)
      .mockRejectedValueOnce(startupError)
      .mockRejectedValueOnce(startupError)
      .mockRejectedValueOnce(startupError)
      .mockRejectedValueOnce(startupError)
      .mockResolvedValueOnce([existingSession]);

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(1);
      expect(screen.getByText("Getting Sub Rosa ready…")).toBeInTheDocument();
      expect(screen.queryByText(/error sending request for url/i)).toBeNull();

      for (const [delay, callCount] of [
        [250, 2],
        [500, 3],
        [1000, 4],
        [2000, 5],
        [2000, 6],
      ] as const) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(delay);
        });
        expect(mocks.listHermesSessions).toHaveBeenCalledTimes(callCount);
        expect(screen.queryByText(/Sub Rosa is still starting/i)).toBeNull();
        expect(screen.queryByText(/error sending request for url/i)).toBeNull();
      }

      expect(screen.getByText("Existing session")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the session loading state when a new session starts during startup retries", async () => {
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    const startupError = new Error(
      "error sending request for url (http://127.0.0.1:65144/api/sessions?limit=100&offset=0&archived=exclude&min_messages=1&order=recent)",
    );
    mocks.listHermesSessions
      .mockRejectedValueOnce(startupError)
      .mockRejectedValueOnce(startupError)
      .mockResolvedValueOnce([
        {
          id: "session-2",
          title: "Spin up a project brief",
          preview: "spin up a project brief",
          last_active: "2026-06-05T12:00:00Z",
        },
      ]);

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(1);
      expect(screen.getByText("Getting Sub Rosa ready…")).toBeInTheDocument();

      // Start a new session mid-retry. The composer is now a TipTap
      // contenteditable whose async input handling deadlocks against fake
      // timers, so drive the new-session path directly (the same code the
      // composer submit runs) with the prompt — deterministic and timer-free.
      await act(async () => {
        window.dispatchEvent(
          new CustomEvent(AGENT_NEW_SESSION_EVENT, {
            detail: { prompt: "spin up a project brief" },
          }),
        );
        await vi.advanceTimersByTimeAsync(0);
      });

      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "spin up a project brief",
      });
      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(2);
      expect(screen.getByText("spin up a project brief")).toBeInTheDocument();
      expect(screen.getByText("Thinking…")).toBeInTheDocument();
      expect(screen.queryByText(/error sending request for url/i)).toBeNull();

      await act(async () => {
        await vi.advanceTimersByTimeAsync(250);
      });

      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(3);
      expect(screen.queryByText(/error sending request for url/i)).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("never announces the restored session as selected while a New Session is pending", async () => {
    // Regression: "New session" from inside a project arms the pending marker
    // and remounts the workspace. Initializing from the last-open restore used
    // to dispatch a mount-time sessions-changed event selecting the old
    // session, which App reads as "switched to existing work" — dropping the
    // pending project assignment before the new session exists.
    window.localStorage.setItem("june:agent:last-open-session", "session-1");
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const sessionDetails: AgentSessionsChangedDetail[] = [];
    const onSessionsChanged = (event: Event) =>
      sessionDetails.push((event as CustomEvent<AgentSessionsChangedDetail>).detail);
    window.addEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);

    try {
      render(<AgentWorkspace />);

      expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
      // The broadcast lands a few microtasks after the fetch resolves, so
      // wait for the event itself rather than just the fetch call.
      await waitFor(() => expect(sessionDetails.length).toBeGreaterThan(0));
      expect(sessionDetails.every((detail) => detail.selectedSessionId == null)).toBe(true);
    } finally {
      window.removeEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);
    }
  });

  it("seeds a bug report chip without submitting", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );

    render(<AgentWorkspace />);

    // The composer opens tagged with a Bug report chip instead of
    // auto-submitting; the user types their report after it.
    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("session.create", expect.anything());
    expect(window.sessionStorage.getItem(AGENT_NEW_SESSION_PENDING_KEY)).toBeNull();
  });

  it("clears a stale new-session draft before seeding a report chip", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "stale hero draft");

    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, {
          detail: { category: "bug" },
        }),
      );
    });

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    expect(screen.getByRole("textbox")).not.toHaveTextContent("stale hero draft");
  });

  it("seeds a report chip immediately when the composer is already open", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByRole("textbox")).toBeInTheDocument();

    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, {
          detail: { category: "bug" },
        }),
      );
    });

    // The chip lands in the next editor transaction (tiptap 3.31 dispatches
    // it after the event handler returns), so wait for it rather than assume
    // it is synchronous; the assertion that matters is the second one.
    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("session.create", expect.anything());
  });

  it("seeds a report chip while the current session is still running", async () => {
    const user = userEvent.setup();
    let resolveSubmit: (() => void) | undefined;
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (method === "prompt.submit") {
        return new Promise((resolve) => {
          resolveSubmit = () => resolve({});
        });
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "keep working");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    expect(await screen.findByRole("button", { name: "Stop Sub Rosa" })).toBeInTheDocument();

    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, {
          detail: { category: "feedback" },
        }),
      );
    });

    expect(await screen.findByText("Feedback")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start session" })).toBeDisabled();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("session.create", expect.anything());

    await act(async () => {
      resolveSubmit?.();
    });
  });

  it("wraps a submitted issue report for June and waits for explicit send", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });

    render(<AgentWorkspace />);

    // Wait for the Bug report chip to seed, then type the report after it.
    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    const composer = await screen.findByRole("textbox");
    await user.type(composer, "The recorder crashes after long meetings");
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.drop(form as HTMLFormElement, {
      dataTransfer: {
        files: [new File(["png"], "screenshot.png", { type: "image/png" })],
      },
    });
    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Start session" }));

    // June gets the investigation framing, with the user's words inside it.
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );
    const submitted = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    )?.[1] as { text: string };
    expect(submitted.text).toContain("The recorder crashes after long meetings");
    expect(submitted.text).toContain(`Attached files copied into the ${PRODUCT_NAME} workspace:`);
    expect(submitted.text).toContain(
      "Use these file paths when inspecting or operating on the files.",
    );
    expect(submitted.text).not.toContain("June Hermes");
    // The transcript shows the user's words only — the investigation
    // framing is plumbing between June and the runtime, never UI.
    expect(await screen.findByText(/The recorder crashes after long meetings/)).toBeInTheDocument();
    expect(screen.queryByText(/in-app reporting flow/)).toBeNull();
    expect(screen.queryByText(/---USER REPORT---/)).toBeNull();
    // The report waits for June's diagnosis; nothing is filed yet.
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();

    const reads = holdSessionMessageReads();
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    // Sending waits on the diagnosis refresh, held until June's reply lands.
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await reads.answer(
      [
        {
          id: "m1",
          role: "user",
          content: submitted.text,
          timestamp: "2026-06-11T10:00:00Z",
        },
        {
          id: "m2",
          role: "assistant",
          content: "The screenshot shows the recorder stuck on saving.",
          timestamp: "2026-06-11T10:00:10Z",
        },
      ],
      { releaseHeld: true },
    );

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes after long meetings",
        agentDiagnosis: "The screenshot shows the recorder stuck on saving.",
        attachmentNames: ["screenshot.png"],
        attachmentPaths: [
          "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/screenshot.png",
        ],
        sessionId: "session-2",
      }),
    );
    expect(
      await screen.findByText(/filed at https:\/\/github.com\/Irdanwen\/sub-rosa\/issues\/12/),
    ).toBeInTheDocument();
    // Drain the post-terminal refresh timer before the test ends so its
    // session refetch cannot land inside a later test's render.
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("does not use an old assistant reply as an existing-session report diagnosis", async () => {
    const user = userEvent.setup();
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "Earlier question",
        timestamp: "2026-06-11T10:00:00Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "Earlier unrelated diagnosis.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(
      await screen.findByRole("button", {
        name: "Attach files or tag this message",
      }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "Bug report" }));
    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(
      await screen.findByRole("textbox"),
      "The recorder crashes from this existing chat",
    );
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-1" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes from this existing chat",
        agentDiagnosis: undefined,
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-1",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("uses created_at for existing-session report diagnosis filtering", async () => {
    const user = userEvent.setup();
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "Earlier unrelated diagnosis.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(
      await screen.findByRole("button", {
        name: "Attach files or tag this message",
      }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "Bug report" }));
    await user.type(
      await screen.findByRole("textbox"),
      "The recorder crashes from this existing chat",
    );
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-1" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "Earlier unrelated diagnosis.",
        timestamp: "2026-06-11T10:00:10Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "The report turn reproduced the crash.",
        created_at: Math.ceil((Date.now() + 5000) / 1000),
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes from this existing chat",
        agentDiagnosis: "The report turn reproduced the crash.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-1",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("keeps chunk boundary spaces in issue report agent diagnosis", async () => {
    const user = userEvent.setup();
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(
      await screen.findByRole("button", {
        name: "Attach files or tag this message",
      }),
    );
    await user.click(await screen.findByRole("menuitem", { name: "Bug report" }));
    await user.type(await screen.findByRole("textbox"), "Agent response text is losing spaces");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-1" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: [
          "Let me get the full",
          " details: ",
          { text: "read releases to get detailed" },
          { text: " information" },
          " more",
          " efficiently.",
        ],
        timestamp: new Date(Date.now() + 1000).toISOString(),
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "Agent response text is losing spaces",
        agentDiagnosis:
          "Let me get the full details: read releases to get detailed information more efficiently.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-1",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("allows second-precision diagnosis timestamps near the report boundary", async () => {
    const user = userEvent.setup();
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The same-second diagnosis is relevant.",
        created_at: Date.parse("2026-06-11T10:00:10Z") / 1000,
      },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    await screen.findByRole("textbox");
    act(() => {
      window.dispatchEvent(
        new CustomEvent("june-agent-issue-report-delivery-settled", {
          detail: {
            sessionId: "session-1",
            report: {
              category: "bug",
              description: "The recorder crashes from this existing chat",
              followUps: [],
              attachmentNames: [],
              attachmentPaths: [],
              diagnosisStartedAt: "2026-06-11T10:00:10.750Z",
            },
            result: {
              sent: false,
              errorMessage: "The issue report could not be sent. Network down.",
            },
          },
        }),
      );
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes from this existing chat",
        agentDiagnosis: "The same-second diagnosis is relevant.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-1",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("sends a report when the diagnosis refresh stalls", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    const reads = holdSessionMessageReads();
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    // The refresh the finished turn queued starts and never answers; the
    // read delivery makes once it stops waiting gets the diagnosis.
    await waitFor(() => expect(reads.heldCount()).toBe(1), { timeout: 3000 });
    await reads.answer(
      [
        {
          id: "m1",
          role: "assistant",
          content: "The recorder failed while saving.",
          timestamp: new Date().toISOString(),
        },
      ],
      { releaseHeld: false },
    );
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();

    await waitFor(
      () =>
        expect(mocks.submitIssueReport).toHaveBeenCalledWith({
          category: "bug",
          description: "The recorder crashes after long meetings",
          agentDiagnosis: "The recorder failed while saving.",
          attachmentNames: [],
          attachmentPaths: [],
          sessionId: "session-2",
        }),
      { timeout: 3000 },
    );
  }, 15_000);

  it("appends report follow-ups before filing", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();

    await user.type(await screen.findByRole("textbox"), "It also loses the transcript");
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => {
      const promptSubmits = mocks.gatewayRequest.mock.calls.filter(
        ([method]) => method === "prompt.submit",
      );
      const followUpSubmit = promptSubmits[promptSubmits.length - 1]?.[1] as {
        session_id: string;
        text: string;
      };
      expect(followUpSubmit).toEqual({
        session_id: "runtime-session-2",
        text: "It also loses the transcript",
      });
    });

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Follow-up added/)).toBeInTheDocument();
    const followUpDiagnosisAt = new Date(Date.now() + 1000).toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The added note points to transcript persistence.",
        timestamp: followUpDiagnosisAt,
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description:
          "The recorder crashes after long meetings\n\nFollow-up comments:\n1. It also loses the transcript",
        agentDiagnosis: "The added note points to transcript persistence.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-2",
      }),
    );
    expect(
      await screen.findByText(/filed at https:\/\/github.com\/Irdanwen\/sub-rosa\/issues\/12/),
    ).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a review-ready report after leaving and returning", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    first.unmount();
    render(<AgentWorkspace />);

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes after long meetings",
        agentDiagnosis: "The recorder failed while saving.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-2",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a review-ready report after an app restart", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.drop(form as HTMLFormElement, {
      dataTransfer: {
        files: [new File(["png"], "screenshot.png", { type: "image/png" })],
      },
    });
    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Start session" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    first.unmount();
    resetAgentSessionContinuity();
    mocks.gatewayEventHandlers.clear();

    const restoredSession = {
      id: "session-2",
      title: "Issue report",
      preview: "The recorder crashes after long meetings",
      last_active: "2026-06-11T10:00:10Z",
    };
    mocks.listHermesSessions.mockResolvedValue([restoredSession]);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);
    render(<AgentWorkspace initialSession={restoredSession} />);

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description: "The recorder crashes after long meetings",
        agentDiagnosis: "The recorder failed while saving.",
        attachmentNames: ["screenshot.png"],
        attachmentPaths: [
          "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/screenshot.png",
        ],
        sessionId: "session-2",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a pending report follow-up after leaving before June answers", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });
    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });

    const persistedAt = new Date().toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "The recorder crashes after long meetings",
        timestamp: persistedAt,
      },
      {
        id: "m2",
        role: "user",
        content: "It also drops audio",
        timestamp: persistedAt,
      },
      {
        id: "m3",
        role: "assistant",
        content: "The follow-up points to dropped audio persistence.",
        timestamp: persistedAt,
      },
    ]);
    first.unmount();
    render(<AgentWorkspace />);

    expect(await screen.findByText(/Follow-up added/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenCalledWith({
        category: "bug",
        description:
          "The recorder crashes after long meetings\n\nFollow-up comments:\n1. It also drops audio",
        agentDiagnosis: "The follow-up points to dropped audio persistence.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-2",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("does not restore a report after leaving during successful delivery", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let resolveDelivery: ((value: { received: boolean }) => void) | undefined;
    mocks.submitIssueReport.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveDelivery = resolve;
        }),
    );
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);
    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    first.unmount();
    await act(async () => {
      resolveDelivery?.({ received: true });
      await Promise.resolve();
    });
    const sessionLoadsBeforeRemount = mocks.listHermesSessions.mock.calls.length;
    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.listHermesSessions.mock.calls.length).toBeGreaterThan(sessionLoadsBeforeRemount),
    );
    expect(screen.queryByText(/Report ready/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Send report" })).toBeNull();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a report after leaving during failed delivery", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let rejectDelivery: ((error: Error) => void) | undefined;
    mocks.submitIssueReport.mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          rejectDelivery = reject;
        }),
    );
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);
    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    first.unmount();
    await act(async () => {
      rejectDelivery?.(new Error("network down"));
      await Promise.resolve();
    });
    const sessionLoadsBeforeRemount = mocks.listHermesSessions.mock.calls.length;
    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.listHermesSessions.mock.calls.length).toBeGreaterThan(sessionLoadsBeforeRemount),
    );
    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send report" })).toBeEnabled();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("keeps a newer follow-up draft when an older report delivery finishes", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let resolveFirstDelivery: ((value: { received: boolean }) => void) | undefined;
    mocks.submitIssueReport
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveFirstDelivery = resolve;
          }),
      )
      .mockResolvedValue({ received: true });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => {
      const promptSubmits = mocks.gatewayRequest.mock.calls.filter(
        ([method]) => method === "prompt.submit",
      );
      const followUpSubmit = promptSubmits[promptSubmits.length - 1]?.[1] as {
        session_id: string;
        text: string;
      };
      expect(followUpSubmit).toEqual({
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Follow-up added/)).toBeInTheDocument();
    await act(async () => {
      resolveFirstDelivery?.({ received: true });
      await Promise.resolve();
    });

    expect(await screen.findByText(/Follow-up added/)).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m2",
        role: "assistant",
        content: "The follow-up points to dropped audio persistence.",
        timestamp: new Date(Date.now() + 1000).toISOString(),
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenLastCalledWith({
        category: "bug",
        description:
          "The recorder crashes after long meetings\n\nFollow-up comments:\n1. It also drops audio",
        agentDiagnosis: "The follow-up points to dropped audio persistence.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-2",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("does not restore a stale report when an older delivery fails during a follow-up", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let rejectFirstDelivery: ((error: Error) => void) | undefined;
    mocks.submitIssueReport
      .mockImplementationOnce(
        () =>
          new Promise((_resolve, reject) => {
            rejectFirstDelivery = reject;
          }),
      )
      .mockResolvedValue({ received: true });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });

    await act(async () => {
      rejectFirstDelivery?.(new Error("network down"));
      await Promise.resolve();
    });

    expect(screen.queryByRole("button", { name: "Send report" })).toBeNull();
    expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Follow-up added/)).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m2",
        role: "assistant",
        content: "The follow-up points to dropped audio persistence.",
        timestamp: new Date(Date.now() + 1000).toISOString(),
      },
    ]);
    await user.click(screen.getByRole("button", { name: "Send report" }));

    await waitFor(() =>
      expect(mocks.submitIssueReport).toHaveBeenLastCalledWith({
        category: "bug",
        description:
          "The recorder crashes after long meetings\n\nFollow-up comments:\n1. It also drops audio",
        agentDiagnosis: "The follow-up points to dropped audio persistence.",
        attachmentNames: [],
        attachmentPaths: [],
        sessionId: "session-2",
      }),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("does not restore a delivered report when a follow-up submit fails", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let resolveFirstDelivery: ((value: { received: boolean }) => void) | undefined;
    let rejectFollowUp: ((error: Error) => void) | undefined;
    mocks.submitIssueReport.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveFirstDelivery = resolve;
        }),
    );
    mocks.gatewayRequest.mockImplementation((method: string, args?: unknown) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (
        method === "prompt.submit" &&
        typeof args === "object" &&
        args &&
        "text" in args &&
        args.text === "It also drops audio"
      ) {
        return new Promise((_resolve, reject) => {
          rejectFollowUp = reject;
        });
      }
      return Promise.resolve({});
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });

    await act(async () => {
      resolveFirstDelivery?.({ received: true });
      await Promise.resolve();
    });
    await act(async () => {
      rejectFollowUp?.(new Error("gateway down"));
      await Promise.resolve();
    });

    await waitFor(() => expect(screen.queryByRole("button", { name: "Send report" })).toBeNull());
    expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1);
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a report when delivery and a follow-up submit both fail", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let rejectFirstDelivery: ((error: Error) => void) | undefined;
    let rejectFollowUp: ((error: Error) => void) | undefined;
    mocks.submitIssueReport.mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectFirstDelivery = reject;
        }),
    );
    mocks.gatewayRequest.mockImplementation((method: string, args?: unknown) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (
        method === "prompt.submit" &&
        typeof args === "object" &&
        args &&
        "text" in args &&
        args.text === "It also drops audio"
      ) {
        return new Promise((_resolve, reject) => {
          rejectFollowUp = reject;
        });
      }
      return Promise.resolve({});
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1));

    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });

    await act(async () => {
      rejectFirstDelivery?.(new Error("network down"));
      await Promise.resolve();
    });
    expect(screen.queryByRole("button", { name: "Send report" })).toBeNull();

    await act(async () => {
      rejectFollowUp?.(new Error("gateway down"));
      await Promise.resolve();
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
    expect(mocks.submitIssueReport).toHaveBeenCalledTimes(1);
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a report when a follow-up submit fails before delivery starts", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    mocks.gatewayRequest.mockImplementation((method: string, args?: unknown) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (
        method === "prompt.submit" &&
        typeof args === "object" &&
        args &&
        "text" in args &&
        args.text === "It also drops audio"
      ) {
        return Promise.reject(new Error("gateway down"));
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
    });
    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("restores a report after leaving during a failed follow-up submit", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let rejectFollowUp: ((error: Error) => void) | undefined;
    mocks.gatewayRequest.mockImplementation((method: string, args?: unknown) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (
        method === "prompt.submit" &&
        typeof args === "object" &&
        args &&
        "text" in args &&
        args.text === "It also drops audio"
      ) {
        return new Promise((_resolve, reject) => {
          rejectFollowUp = reject;
        });
      }
      return Promise.resolve({});
    });

    const first = render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => {
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "It also drops audio",
      });
      expect(rejectFollowUp).toBeDefined();
    });

    first.unmount();
    await act(async () => {
      rejectFollowUp?.(new Error("gateway down"));
      await Promise.resolve();
    });

    const sessionLoadsBeforeRemount = mocks.listHermesSessions.mock.calls.length;
    render(<AgentWorkspace />);
    await waitFor(() =>
      expect(mocks.listHermesSessions.mock.calls.length).toBeGreaterThan(sessionLoadsBeforeRemount),
    );

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.queryByText(/Follow-up added/)).toBeNull();
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("does not promote a queued report follow-up after resume fails", async () => {
    const user = userEvent.setup();
    const report = {
      category: "bug" as const,
      description: "The recorder crashes after long meetings",
      followUps: [],
      attachmentNames: [],
      attachmentPaths: [],
    };
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.reject(new Error("runtime mapping lost"));
      }
      return Promise.resolve({});
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    const { unmount } = render(<AgentWorkspace initialSession={existingSession} />);

    await screen.findByRole("textbox");
    act(() => {
      window.dispatchEvent(
        new CustomEvent("june-agent-issue-report-delivery-settled", {
          detail: {
            sessionId: "session-1",
            report,
            result: {
              sent: false,
              errorMessage: "The issue report could not be sent. Network down.",
            },
          },
        }),
      );
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "It also drops audio");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.resume", {
        session_id: "session-1",
        cols: 96,
      }),
    );
    expect(await screen.findByText("runtime mapping lost")).toBeInTheDocument();
    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.queryByText(/Follow-up added/)).toBeNull();

    const messageFetchesBeforeRemount = mocks.listHermesSessionMessages.mock.calls.length;
    unmount();
    render(<AgentWorkspace initialSession={existingSession} />);
    await waitFor(() =>
      expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(
        messageFetchesBeforeRemount,
      ),
    );
    await act(() => Promise.resolve());

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    expect(screen.queryByText(/Follow-up added/)).toBeNull();
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
  });

  it("does not show a failed issue report banner after switching away", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let rejectIssueReport: ((error: Error) => void) | undefined;
    mocks.submitIssueReport.mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          rejectIssueReport = reject;
        }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "The recorder crashes after long meetings",
        timestamp: "2026-06-11T10:00:00Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });
    await user.click(await screen.findByRole("button", { name: "Send report" }));
    await waitFor(() => expect(mocks.submitIssueReport).toHaveBeenCalled());

    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });
    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();

    await act(async () => {
      rejectIssueReport?.(new Error("upstream_provider_failed"));
      await Promise.resolve();
    });

    expect(screen.queryByText(/The issue report could not be sent/)).toBeNull();
    expect(screen.queryByText(/upstream_provider_failed/)).toBeNull();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("clears a failed issue report banner after a successful retry", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    // The first delivery fails only once the test has seen it sending: an
    // immediate rejection could clear "Sending" before the query ran.
    let rejectFirstDelivery: ((error: Error) => void) | undefined;
    mocks.submitIssueReport
      .mockImplementationOnce(
        () =>
          new Promise((_, reject) => {
            rejectFirstDelivery = reject;
          }),
      )
      .mockResolvedValue({
        received: true,
        delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
      });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "assistant",
        content: "The recorder failed while saving.",
        timestamp: "2026-06-11T10:00:10Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send report" }));
    expect(await screen.findByText("Sending")).toBeInTheDocument();
    await waitFor(() => expect(rejectFirstDelivery).toBeDefined(), { timeout: 3000 });
    await act(async () => {
      rejectFirstDelivery?.(new Error("upstream_provider_failed"));
    });
    expect(await screen.findByText(/The issue report could not be sent/)).toBeInTheDocument();
    expect(screen.getByText(/upstream_provider_failed/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Send report" }));

    expect(
      await screen.findByText(/filed at https:\/\/github.com\/Irdanwen\/sub-rosa\/issues\/12/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/The issue report could not be sent/)).toBeNull();
    expect(screen.queryByText(/upstream_provider_failed/)).toBeNull();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("keeps report sending disabled while attachment imports are pending", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), category: "bug" }),
    );
    let resolveImport:
      | ((file: {
          name: string;
          path: string;
          rootLabel: string;
          size: number;
          previewDataUrl: null;
        }) => void)
      | undefined;
    mocks.importHermesBridgeFileBytes.mockImplementationOnce((name: string) =>
      new Promise((resolve) => {
        resolveImport = resolve;
      }).then(() => ({
        name,
        path: `/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/${name}`,
        rootLabel: "Workspace",
        size: 5,
        previewDataUrl: null,
      })),
    );
    mocks.submitIssueReport.mockResolvedValue({
      received: true,
      delivery: { filed: { urls: ["https://github.com/Irdanwen/sub-rosa/issues/12"] } },
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("Bug report")).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox"), "The recorder crashes after long meetings");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: expect.stringContaining("---USER REPORT---"),
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({ type: "turn.completed", session_id: "runtime-session-2" });
      }
    });

    expect(await screen.findByText(/Report ready/)).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));

    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.drop(form as HTMLFormElement, {
      dataTransfer: {
        files: [new File(["logs"], "logs.txt", { type: "text/plain" })],
      },
    });

    await waitFor(() =>
      expect(mocks.importHermesBridgeFileBytes).toHaveBeenCalledWith(
        "logs.txt",
        expect.any(Uint8Array),
      ),
    );
    expect(screen.getByRole("button", { name: "Attaching files" })).toBeDisabled();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();

    await act(async () => {
      resolveImport?.({
        name: "logs.txt",
        path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/logs.txt",
        rootLabel: "Workspace",
        size: 5,
        previewDataUrl: null,
      });
      await Promise.resolve();
    });

    expect(await screen.findByText("logs.txt")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send message first" })).toBeDisabled();
    expect(mocks.submitIssueReport).not.toHaveBeenCalled();
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));
  });

  it("labels anonymous-only agent models as anonymous mode", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "anonymous-only",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "anonymous-only",
      models: [
        {
          provider: "venice",
          id: "anonymous-only",
          name: "Anonymous Only",
          modelType: "text",
          privacy: "anonymous",
          traits: [],
          capabilities: [],
        },
      ],
    });

    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Anonymous mode")).toBeInTheDocument();
    // The session bar badge carries the privacy mode alone; the model name
    // lives on the composer's model trigger. The badge's accessible name
    // carries the mode description.
    expect(screen.getByRole("button", { name: "Model: Anonymous Only" })).toBeInTheDocument();
    expect(
      screen.getByLabelText(new RegExp(`^Anonymous mode - ${ANONYMOUS_MODEL_DESCRIPTION}`)),
    ).toBeInTheDocument();
    expect(screen.queryByText("Private mode")).not.toBeInTheDocument();
  });

  it("honors the published private policy over e2ee capabilities and explains it on hover", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "e2ee-glm",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "e2ee-glm",
      models: [
        {
          provider: "venice",
          id: "e2ee-glm",
          name: "E2EE GLM",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["e2ee"],
        },
      ],
    });

    const user = userEvent.setup();
    render(<AgentWorkspace initialSession={existingSession} />);

    const badge = await screen.findByText("Private mode");
    expect(screen.queryByText("E2EE")).not.toBeInTheDocument();

    // The hover callout replaces the native title tooltip.
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    await user.hover(badge);
    expect(await screen.findByRole("tooltip")).toHaveTextContent(PRIVATE_MODEL_DESCRIPTION);
    await user.unhover(badge);
    await waitFor(() => expect(screen.queryByRole("tooltip")).not.toBeInTheDocument());
  });

  it("opens the model picker from the composer's model trigger", async () => {
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    // The session composer carries the same model trigger as the hero.
    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));

    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });
    expect(within(dialog).getByRole("option", { name: /GLM 5\.2/ })).toBeInTheDocument();
  });

  it("switches the text model only for the active chat", async () => {
    // Tool-capable catalog: the picker refuses tool-less models for the
    // agent, so the switch target must support function calling.
    const catalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "kimi-k2-6",
        name: "Kimi K2.6",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "anonymous-only",
        name: "Anonymous Only",
        modelType: "text",
        privacy: "anonymous",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: catalog,
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });

    // The popover opens on the suggested picks (GLM 5.2 is curated); the
    // switch target only exists in the full catalog behind All models.
    await user.click(within(dialog).getByRole("button", { name: "All models" }));
    const panel = await screen.findByRole("group", {
      name: "All text models",
    });
    await user.click(within(panel).getByRole("option", { name: /Anonymous Only/ }));

    expect(mocks.setVeniceModel).not.toHaveBeenCalled();
    // The composer trigger reflects the new model and the session bar badge
    // its privacy mode.
    expect(
      await screen.findByRole("button", { name: "Model: Anonymous Only" }),
    ).toBeInTheDocument();
    expect(mocks.ensureHermesBridgeSession).not.toHaveBeenCalledWith({
      sessionId: "session-1",
      model: "anonymous-only",
    });
    expect(await screen.findByText("Anonymous mode")).toBeInTheDocument();
    expect(screen.queryByText("Private mode")).not.toBeInTheDocument();
  });

  it("keeps another active chat on its own model after switching the current chat", async () => {
    const catalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "kimi-k2-6",
        name: "Kimi K2.6",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "anonymous-only",
        name: "Anonymous Only",
        modelType: "text",
        privacy: "anonymous",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];
    const secondSession = {
      ...existingSession,
      id: "session-2",
      title: "Second session",
      preview: "Second preview",
      last_active: "2026-06-04T12:05:00Z",
      model: "kimi-k2-6",
    };
    mocks.listHermesSessions.mockResolvedValue([existingSession, secondSession]);
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: catalog,
    });
    const user = userEvent.setup();

    const { rerender } = render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });
    await user.click(within(dialog).getByRole("button", { name: "All models" }));
    const panel = await screen.findByRole("group", {
      name: "All text models",
    });
    await user.click(within(panel).getByRole("option", { name: /Anonymous Only/ }));

    expect(
      await screen.findByRole("button", { name: "Model: Anonymous Only" }),
    ).toBeInTheDocument();

    rerender(<AgentWorkspace initialSession={secondSession} />);

    expect(await screen.findByRole("button", { name: "Model: Kimi K2.6" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Model: Anonymous Only" })).not.toBeInTheDocument();
  });

  it("keeps an existing chat model when generation model settings change", async () => {
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Private mode")).toBeInTheDocument();

    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "anonymous-only",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "anonymous-only",
      models: [
        {
          provider: "venice",
          id: "zai-org-glm-5-2",
          name: "GLM 5.2",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "anonymous-only",
          name: "Anonymous Only",
          modelType: "text",
          privacy: "anonymous",
          traits: [],
          capabilities: [],
        },
      ],
    });

    act(() => {
      window.dispatchEvent(
        new CustomEvent(PROVIDER_MODEL_SETTINGS_CHANGED_EVENT, {
          detail: { mode: "generation", modelId: "anonymous-only" },
        }),
      );
    });

    expect(await screen.findByText("Private mode")).toBeInTheDocument();
    expect(screen.queryByText("Anonymous mode")).not.toBeInTheDocument();
  });

  it("keeps late-loaded existing chats on the default they first inherited", async () => {
    const catalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "anonymous-only",
        name: "Anonymous Only",
        modelType: "text",
        privacy: "anonymous",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];
    const sessionResolvers: Array<(sessions: (typeof existingSession)[]) => void> = [];
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: catalog,
    });
    mocks.listHermesSessions.mockImplementation(
      () =>
        new Promise<(typeof existingSession)[]>((resolve) => {
          sessionResolvers.push(resolve);
        }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByRole("button", { name: "Model: GLM 5.2" })).toBeInTheDocument();
    await waitFor(() => expect(sessionResolvers.length).toBeGreaterThan(0));

    mocks.listHermesSessions.mockResolvedValue([existingSession]);
    await act(async () => {
      for (const resolveSessions of sessionResolvers) {
        resolveSessions([existingSession]);
      }
    });
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    const settingsCalls = mocks.providerModelSettings.mock.calls.length;
    const modelListCalls = mocks.listVeniceModels.mock.calls.length;
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "anonymous-only",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "anonymous-only",
      models: catalog,
    });
    act(() => {
      window.dispatchEvent(
        new CustomEvent(PROVIDER_MODEL_SETTINGS_CHANGED_EVENT, {
          detail: { mode: "generation", modelId: "anonymous-only" },
        }),
      );
    });

    await waitFor(() =>
      expect(mocks.providerModelSettings.mock.calls.length).toBeGreaterThan(settingsCalls),
    );
    await waitFor(() =>
      expect(mocks.listVeniceModels.mock.calls.length).toBeGreaterThan(modelListCalls),
    );
    expect(screen.getByRole("button", { name: "Model: GLM 5.2" })).toBeInTheDocument();
    expect(screen.queryByText("Anonymous mode")).not.toBeInTheDocument();
  });

  it("keeps an explicit chat model when a refresh returns a stale server model", async () => {
    const catalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "anonymous-only",
        name: "Anonymous Only",
        modelType: "text",
        privacy: "anonymous",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: catalog,
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });
    await user.click(within(dialog).getByRole("button", { name: "All models" }));
    const panel = await screen.findByRole("group", {
      name: "All text models",
    });
    await user.click(within(panel).getByRole("option", { name: /Anonymous Only/ }));
    expect(
      await screen.findByRole("button", { name: "Model: Anonymous Only" }),
    ).toBeInTheDocument();

    const sessionListCalls = mocks.listHermesSessions.mock.calls.length;
    mocks.listHermesSessions.mockResolvedValue([{ ...existingSession, model: "zai-org-glm-5-2" }]);

    await user.type(screen.getByRole("textbox"), "continue");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.listHermesSessions.mock.calls.length).toBeGreaterThan(sessionListCalls),
    );
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Model: Anonymous Only" })).toBeInTheDocument(),
    );
    expect(screen.queryByText("Private mode")).not.toBeInTheDocument();
  });

  it("uses the new-chat composer picker to update the default model", async () => {
    const catalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "anonymous-only",
        name: "Anonymous Only",
        modelType: "text",
        privacy: "anonymous",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    mocks.listHermesSessions.mockResolvedValue([]);
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: catalog,
    });
    const user = userEvent.setup();

    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });
    await user.click(within(dialog).getByRole("button", { name: "All models" }));
    const panel = await screen.findByRole("group", {
      name: "All text models",
    });
    await user.click(within(panel).getByRole("option", { name: /Anonymous Only/ }));

    await waitFor(() =>
      expect(mocks.setVeniceModel).toHaveBeenCalledWith("generation", "anonymous-only"),
    );
    expect(mocks.ensureHermesBridgeSession).not.toHaveBeenCalledWith({
      sessionId: expect.any(String),
      model: "anonymous-only",
    });
  });

  it("ignores a stale pending New Session marker left over from a reload", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now() - 60_000,
        prompt: "stale prompt from before the reload",
      }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    expect(window.sessionStorage.getItem(AGENT_NEW_SESSION_PENDING_KEY)).toBeNull();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith(
      "prompt.submit",
      expect.objectContaining({ text: "stale prompt from before the reload" }),
    );
  });

  it("submits a double-delivered New Session prompt only once", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), prompt: "audit the repo" }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "audit the repo",
      }),
    );

    // App.tsx marks the pending marker AND fires the window event in a
    // setTimeout — the event lands after the mount already consumed the
    // marker. The echo must not create a second session.
    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, {
          detail: { prompt: "audit the repo" },
        }),
      );
    });
    await act(async () => {
      await Promise.resolve();
    });

    const sessionCreates = mocks.gatewayRequest.mock.calls.filter(
      ([method]) => method === "session.create",
    );
    expect(sessionCreates).toHaveLength(1);
  });

  it("restores the last open session after a reload", async () => {
    window.localStorage.setItem("june:agent:last-open-session", "session-1");
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-2",
        title: "Newer session",
        preview: "More recent work",
        last_active: "2026-06-05T12:00:00Z",
      },
      existingSession,
    ]);

    render(<AgentWorkspace />);

    // Without the restore, the workspace would select the newest session
    // (session-2); the persisted id must win — the restored session's title
    // is the one in the session bar and its messages are the ones fetched.
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() => expect(mocks.listHermesSessionMessages).toHaveBeenCalledWith("session-1"));
    expect(mocks.listHermesSessionMessages).not.toHaveBeenCalledWith("session-2");
    expect(screen.queryByText("Newer session")).toBeNull();
  });

  it("honors an initial session id before session metadata is available", async () => {
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-2",
        title: "Newer session",
        preview: "More recent work",
        last_active: "2026-06-05T12:00:00Z",
      },
      existingSession,
    ]);

    render(<AgentWorkspace initialSessionId="session-1" />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() => expect(mocks.listHermesSessionMessages).toHaveBeenCalledWith("session-1"));
    expect(mocks.listHermesSessionMessages).not.toHaveBeenCalledWith("session-2");
    expect(screen.queryByText("Newer session")).toBeNull();
  });

  it("restores an in-flight new session across a remount (settings round trip)", async () => {
    // Start a brand-new session whose first turn is still running: Hermes has
    // persisted nothing yet (no messages, absent from the server session
    // list), so every trace of the run lives in component state. Navigating
    // to Settings and back unmounts and remounts the workspace — without the
    // continuity snapshot the session came back as an empty "Untitled
    // session" that nothing ever refreshed.
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), prompt: "audit the repo" }),
    );
    const first = render(<AgentWorkspace />);
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "audit the repo",
      }),
    );
    expect(await screen.findByText("audit the repo")).toBeInTheDocument();
    expect(await screen.findByText("Summarize Current Page")).toBeInTheDocument();

    first.unmount();
    render(<AgentWorkspace />);

    // The sent message and the session title survive the round trip.
    expect(await screen.findByText("audit the repo")).toBeInTheDocument();
    expect(await screen.findByText("Summarize Current Page")).toBeInTheDocument();
    expect(screen.queryByText("Untitled session")).toBeNull();
    // The run is still treated as working, so the reconcile poll can pick it
    // up: the composer offers the stop control instead of an idle send.
    expect(await screen.findByRole("button", { name: "Stop Sub Rosa" })).toBeInTheDocument();
  });

  it("renames prompt-like existing session titles after messages load", async () => {
    const rawTitle = "I want you to keep this running inside my CLI";
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-raw",
        title: rawTitle,
        preview: rawTitle,
        last_active: "2026-06-04T12:00:00Z",
      },
    ]);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "user",
        content: rawTitle,
        timestamp: "2026-06-04T12:00:00Z",
      },
    ]);
    mocks.suggestAgentSessionTitle.mockResolvedValue({
      title: "CLI Run Tracking",
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("CLI Run Tracking")).toBeInTheDocument();
  });

  it("keeps chunk boundary spaces when suggesting session titles", async () => {
    const rawTitle = "I want you to find the release details";
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-raw",
        title: rawTitle,
        preview: rawTitle,
        last_active: "2026-06-04T12:00:00Z",
      },
    ]);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "user",
        content: ["Find the full", " details", " more", " efficiently"],
        timestamp: "2026-06-04T12:00:00Z",
      },
    ]);
    mocks.suggestAgentSessionTitle.mockResolvedValue({
      title: "Release Details",
    });

    render(<AgentWorkspace />);

    expect(await screen.findByText("Release Details")).toBeInTheDocument();
    expect(mocks.suggestAgentSessionTitle).toHaveBeenCalledWith(
      "Find the full details more efficiently",
    );
  });

  it("renders an earlier CLI access request as a note of what replaced it", async () => {
    // Lot C4.5: the setting is retired; an old transcript's token says what
    // replaced it (the engine of a code run) and offers nothing to enable.
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "a1",
        role: "assistant",
        content: "The sandbox blocks Codex's state folders.\n\n[REQUEST:AGENT_CLI_ACCESS]",
        timestamp: "2026-06-12T10:00:05Z",
      },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Agent CLI access was replaced")).toBeInTheDocument();
    expect(screen.getByText(/--engine opencode/)).toBeInTheDocument();
    expect(screen.queryByText(/REQUEST:AGENT_CLI_ACCESS/)).toBeNull();
    expect(screen.getByText(/sandbox blocks Codex's state folders/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Enable Agent CLI access" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Not now" })).toBeNull();
    expect(mocks.setHermesAgentCliAccess).not.toHaveBeenCalled();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("prompt.submit", expect.anything());
  });

  it("copies visible user and assistant messages", async () => {
    const user = userEvent.setup();
    const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content: "Draft the launch plan",
        timestamp: "2026-06-12T10:00:00Z",
      },
      {
        id: "a1",
        role: "assistant",
        content: "Here is the launch plan.",
        timestamp: "2026-06-12T10:00:05Z",
      },
    ]);

    try {
      render(<AgentWorkspace initialSession={existingSession} />);

      const userTurn = (await screen.findByText("Draft the launch plan")).closest("article");
      const assistantTurn = (await screen.findByText("Here is the launch plan.")).closest(
        "article",
      );
      expect(userTurn).not.toBeNull();
      expect(assistantTurn).not.toBeNull();

      await user.click(
        within(assistantTurn as HTMLElement).getByRole("button", {
          name: "Copy message",
        }),
      );
      expect(writeText).toHaveBeenLastCalledWith("Here is the launch plan.");

      await user.click(
        within(userTurn as HTMLElement).getByRole("button", {
          name: "Copy message",
        }),
      );
      expect(writeText).toHaveBeenLastCalledWith("Draft the launch plan");
    } finally {
      writeText.mockRestore();
    }
  });

  it("edits the last sent message in place: rewinds it, then sends the revision", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content: "Draft the launch plan",
        timestamp: "2026-06-12T10:00:00Z",
      },
      {
        id: "a1",
        role: "assistant",
        content: "Here is the launch plan.",
        timestamp: "2026-06-12T10:00:05Z",
      },
    ]);
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    const userTurn = (await screen.findByText("Draft the launch plan")).closest("article");
    expect(userTurn).not.toBeNull();
    await user.click(
      within(userTurn as HTMLElement).getByRole("button", {
        name: "Edit message",
      }),
    );

    // An inline field on the message itself, not the composer.
    const field = screen.getByRole("textbox", { name: "Edit message" });
    expect(field).toHaveValue("Draft the launch plan");
    expect(
      screen.queryByText("Saving starts a new branch from here. This conversation stays as it is."),
    ).not.toBeInTheDocument();
    await user.type(field, " for sales");
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "Draft the launch plan for sales",
      }),
    );
    const calls = mocks.gatewayRequest.mock.calls.map(([method, params]) => [method, params]);
    const undoIndex = calls.findIndex(
      ([method, params]) =>
        method === "command.dispatch" &&
        (params as { name?: string }).name === "undo" &&
        (params as { session_id?: string }).session_id === "runtime-session-1",
    );
    const submitIndex = calls.findIndex(([method]) => method === "prompt.submit");
    expect(undoIndex).toBeGreaterThanOrEqual(0);
    expect(undoIndex).toBeLessThan(submitIndex);
  });

  it("regenerates the last reply by rewinding it and asking the question again", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "u1", role: "user", content: "Name a colour", timestamp: "2026-06-12T10:00:00Z" },
      { id: "a1", role: "assistant", content: "Blue.", timestamp: "2026-06-12T10:00:05Z" },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string, params?: { name?: string }) => {
      if (method === "session.resume") return Promise.resolve({ session_id: "runtime-session-1" });
      if (method === "command.dispatch" && params?.name === "undo") {
        return Promise.resolve({ type: "prefill", message: "Name a colour" });
      }
      return Promise.resolve({});
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    const reply = (await screen.findByText("Blue.")).closest("article");
    expect(reply).not.toBeNull();
    // Offered on the last reply only, never on the question.
    const question = screen.getByText("Name a colour").closest("article") as HTMLElement;
    expect(within(question).queryByRole("button", { name: "Regenerate reply" })).toBeNull();
    await user.click(
      within(reply as HTMLElement).getByRole("button", { name: "Regenerate reply" }),
    );

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "Name a colour",
      }),
    );
    expect(mocks.gatewayRequest).toHaveBeenCalledWith("command.dispatch", {
      session_id: "runtime-session-1",
      name: "undo",
      arg: "",
    });
  });

  it("offers read aloud and thumbs on a stored reply, and export in the chat menu", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "u1", role: "user", content: "Name a colour", timestamp: "2026-06-12T10:00:00Z" },
      { id: "a1", role: "assistant", content: "Blue.", timestamp: "2026-06-12T10:00:05Z" },
    ]);
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    const reply = (await screen.findByText("Blue.")).closest("article") as HTMLElement;
    for (const name of ["Read aloud", "Good reply", "Bad reply"]) {
      expect(within(reply).getByRole("button", { name })).toBeInTheDocument();
    }
    const question = screen.getByText("Name a colour").closest("article") as HTMLElement;
    expect(within(question).queryByRole("button", { name: "Read aloud" })).toBeNull();
    expect(within(question).queryByRole("button", { name: "Good reply" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Session actions" }));
    expect(screen.getByRole("menuitem", { name: "Export as Markdown" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Export as PDF" })).toBeInTheDocument();
  });

  it("offers to regenerate a question whose pictures its text names", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content:
          "What is this?\n\nAttached files copied into the Sub Rosa workspace:\n- cat.png (Workspace): uploads/cat.png\n\nUse these file paths when inspecting or operating on the files.",
        timestamp: "2026-06-12T10:00:00Z",
      },
      { id: "a1", role: "assistant", content: "A cat.", timestamp: "2026-06-12T10:00:05Z" },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    const reply = (await screen.findByText("A cat.")).closest("article") as HTMLElement;
    const regenerate = within(reply).getByRole("button", { name: "Regenerate reply" });
    expect(regenerate).toBeEnabled();
    expect(regenerate).toHaveAttribute("title", "Regenerate reply");
  });

  it("does not offer to regenerate a question whose picture cannot be found again", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content: "[The user attached an image but analysis failed] What is this?",
        timestamp: "2026-06-12T10:00:00Z",
      },
      { id: "a1", role: "assistant", content: "A cat.", timestamp: "2026-06-12T10:00:05Z" },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    const reply = (await screen.findByText("A cat.")).closest("article") as HTMLElement;
    const regenerate = within(reply).getByRole("button", { name: "Regenerate reply" });
    expect(regenerate).toBeDisabled();
    expect(regenerate).toHaveAttribute(
      "title",
      "A question with images cannot be asked again. Send it anew.",
    );
  });

  it("repairs gateway-glued contractions in assistant prose but not code or user text", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content: "what'sthere",
        timestamp: "2026-06-04T12:00:00Z",
      },
      {
        id: "a1",
        role: "assistant",
        content: "Here'swhat I found. Run `git'sstatus` to check.",
        timestamp: "2026-06-04T12:00:01Z",
      },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    // Assistant prose is de-glued…
    expect(await screen.findByText(/Here's what I found/)).toBeInTheDocument();
    // …but an inline code span keeps the agent's literal text…
    expect(screen.getByText("git'sstatus")).toBeInTheDocument();
    // …and the user's own message is never rewritten.
    expect(screen.getByText("what'sthere")).toBeInTheDocument();
  });

  it("keeps generated titles that begin with past-tense request words", async () => {
    const generatedTitle = "I Wanted Outcomes";
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-generated",
        title: generatedTitle,
        preview: "Finished planning outcomes",
        last_active: "2026-06-04T12:00:00Z",
      },
    ]);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "user",
        content: "plan outcomes",
        timestamp: "2026-06-04T12:00:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText(generatedTitle)).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listHermesSessionMessages).toHaveBeenCalledWith("session-generated"),
    );
    expect(mocks.suggestAgentSessionTitle).not.toHaveBeenCalled();
  });

  it("forgets the persisted session when it is deleted", async () => {
    // The Unrestricted record must die with the session too — deletions
    // arriving via the sidebar event included — or a future session that
    // recycled the id would inherit full write access.
    window.localStorage.setItem(
      "june.agent.unrestrictedSessions",
      JSON.stringify({ "session-1": true }),
    );
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(window.localStorage.getItem("june:agent:last-open-session")).toBe("session-1"),
    );

    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_DELETE_SESSION_EVENT, {
          detail: { sessionId: "session-1" },
        }),
      );
    });

    await waitFor(() =>
      expect(window.localStorage.getItem("june:agent:last-open-session")).toBeNull(),
    );
    expect(window.localStorage.getItem("june.agent.unrestrictedSessions")).toBeNull();
  });

  it("keeps the blank composer after a New Session event during refresh", async () => {
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    expect(screen.queryByText("Existing session")).toBeNull();
  });

  it("clears an existing draft when starting a blank new session", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "stale draft");
    expect(screen.getByRole("textbox")).toHaveTextContent("stale draft");

    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe(""));
    expect(screen.getByRole("button", { name: "Start session" })).toBeDisabled();
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith(
      "prompt.submit",
      expect.objectContaining({ text: "stale draft" }),
    );
  });

  it("restores a session draft after leaving and returning to agent chat", async () => {
    const user = userEvent.setup();
    const first = render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "carry this thought");
    expect(screen.getByRole("textbox")).toHaveTextContent("carry this thought");

    first.unmount();
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole("textbox")).toHaveTextContent("carry this thought"),
    );
  });

  it("restores a session draft with attachments after returning to agent chat", async () => {
    const user = userEvent.setup();
    const first = render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "what is in this image?");

    first.unmount();
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole("textbox")).toHaveTextContent("what is in this image?"),
    );

    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: expect.stringContaining("uploads/screenshot.png"),
      }),
    );
  });

  it("keeps a session draft when starting a blank new session", async () => {
    const user = userEvent.setup();
    const first = render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "come back to this");

    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe(""));

    first.unmount();
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveTextContent("come back to this"));
  });

  it("restores a new-session draft instead of reopening the last session", async () => {
    const user = userEvent.setup();
    window.localStorage.setItem("june:agent:last-open-session", "session-1");
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );

    const first = render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "draft a launch plan");
    expect(screen.getByRole("textbox")).toHaveTextContent("draft a launch plan");

    first.unmount();
    render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole("textbox")).toHaveTextContent("draft a launch plan"),
    );
  });

  it("keeps a new-session draft when a blank New Session event returns to chat", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "do not drop this");

    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });

    await waitFor(() => expect(screen.getByRole("textbox")).toHaveTextContent("do not drop this"));
  });

  it("restores a stored new-session draft instead of reopening the last session", async () => {
    window.localStorage.setItem("june:agent:last-open-session", "session-1");
    window.sessionStorage.setItem(
      "june:agent:new-session-draft",
      JSON.stringify({ text: "stored hero draft", category: null }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveTextContent("stored hero draft"));
  });

  it("restores drafts when switching sessions without remounting", async () => {
    const user = userEvent.setup();
    const secondSession = {
      ...existingSession,
      id: "session-2",
      title: "Second session",
      preview: "Second preview",
      last_active: "2026-06-04T12:05:00Z",
    };
    mocks.listHermesSessions.mockResolvedValue([existingSession, secondSession]);
    const { rerender } = render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "first session draft");

    rerender(<AgentWorkspace initialSession={secondSession} />);

    expect(await screen.findByText("Second session")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe(""));
    await user.type(screen.getByRole("textbox"), "second session draft");

    rerender(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole("textbox")).toHaveTextContent("first session draft"),
    );
  });

  it("clears a cached session draft after sending it", async () => {
    const user = userEvent.setup();
    const first = render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "ship this");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "ship this",
      }),
    );

    first.unmount();
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    // Scope to the composer editor by its label: a still-working restored
    // session also renders the feature 06 steer input (another textbox), so a
    // bare textbox query would be ambiguous here.
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Message Sub Rosa" }).textContent).toBe(""),
    );
  });

  it("submits a pending New Session prompt as a fresh Hermes session", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "summarize the current page",
      }),
    );
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-2",
        title: "Untitled session",
        preview: "summarize the current page",
        last_active: "2026-06-04T12:01:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "summarize the current page",
      }),
    );
    expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.create", {
      title: "Summarize Current Page",
      cols: 96,
    });
    expect(mocks.ensureHermesBridgeSession).toHaveBeenCalledWith({
      sessionId: "session-2",
      title: "Summarize Current Page",
    });
    expect(await screen.findByText("Summarize Current Page")).toBeInTheDocument();
    expect(screen.queryByText("Untitled session")).toBeNull();
    expect(window.sessionStorage.getItem(AGENT_NEW_SESSION_PENDING_KEY)).toBeNull();
  });

  it("stops a working session from the composer", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      // Markers must carry a fresh createdAt or the TTL check discards them.
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "summarize the current page",
      }),
    );
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-2",
        title: "Untitled session",
        preview: "summarize the current page",
        last_active: "2026-06-04T12:01:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "summarize the current page",
      }),
    );

    // The session is now working, so the composer offers a stop control.
    const stop = await screen.findByRole("button", { name: "Stop Sub Rosa" });
    expect(mocks.gatewayEventHandlers.size).toBe(1);
    await userEvent.click(stop);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.interrupt", {
        session_id: "runtime-session-2",
      }),
    );
    // The working flag clears even before any gateway event arrives, so the
    // stop control goes away and the session no longer reads as thinking.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop Sub Rosa" })).toBeNull());
    // Stopping also tears down the per-session gateway listener, so a
    // straggler "running" event can't flip the session back to working.
    expect(mocks.gatewayEventHandlers.size).toBe(0);
  });

  it("stops instantly even when the interrupt request hasn't resolved", async () => {
    // Immediacy regression: the stopped UI must not wait on the gateway
    // round-trip. Make session.interrupt hang forever and assert the Stop
    // control still gives way to Send right away.
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "summarize the current page",
      }),
    );
    mocks.listHermesSessions.mockResolvedValue([
      {
        id: "session-2",
        title: "Untitled session",
        preview: "summarize the current page",
        last_active: "2026-06-04T12:01:00Z",
      },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      // The interrupt never settles — the UI must still reflect stopped.
      if (method === "session.interrupt") {
        return new Promise(() => {});
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "summarize the current page",
      }),
    );

    const stop = await screen.findByRole("button", { name: "Stop Sub Rosa" });
    await userEvent.click(stop);

    // The interrupt request was fired (and never resolves)...
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.interrupt", {
        session_id: "runtime-session-2",
      }),
    );
    // ...yet the Stop control is already gone and the listener torn down,
    // proving the stop did not block on the RPC.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop Sub Rosa" })).toBeNull());
    expect(mocks.gatewayEventHandlers.size).toBe(0);
  });

  it("keeps an opened thinking disclosure open while reasoning streams", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "think out loud",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "think out loud",
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "thinking.delta",
          session_id: "runtime-session-2",
          payload: { delta: "Checking the project state." },
        });
      }
    });

    const label = await screen.findByText("Thinking");
    const details = label.closest("details");
    expect(details).not.toHaveAttribute("open");

    await user.click(label);
    await waitFor(() => expect(details).toHaveAttribute("open"));

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "thinking.delta",
          session_id: "runtime-session-2",
          payload: { delta: " Reading one more file." },
        });
      }
    });

    expect(await screen.findByText(/Reading one more file/)).toBeInTheDocument();
    expect(screen.getByText("Thinking").closest("details")).toHaveAttribute("open");

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "message.complete",
          session_id: "runtime-session-2",
          payload: { text: "Done." },
        });
      }
    });

    expect(await screen.findByText("Thought")).toBeInTheDocument();
    expect(screen.getByText("Thought").closest("details")).toHaveAttribute("open");

    await user.type(screen.getByRole("textbox"), "next request");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "next request",
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "thinking.delta",
          session_id: "runtime-session-2",
          payload: { delta: "Starting the next turn." },
        });
      }
    });
    expect(await screen.findByText("Thinking")).toBeInTheDocument();
    expect(screen.getByText("Thinking").closest("details")).not.toHaveAttribute("open");
  });

  it("keeps tool rows visible outside the thinking disclosure", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "inspect the project",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "inspect the project",
      }),
    );

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "thinking.delta",
          session_id: "runtime-session-2",
          payload: { delta: "Checking the project state." },
        });
        handler({
          type: "tool.start",
          session_id: "runtime-session-2",
          payload: {
            tool_id: "tool-1",
            tool_name: "read_file",
            path: "src/components/agent/AgentWorkspace.tsx",
          },
        });
      }
    });

    const thinkingDetails = (await screen.findByText("Thinking")).closest("details");
    expect(thinkingDetails).toHaveClass("agent-reasoning");
    expect(
      within(thinkingDetails as HTMLElement).getByText("Checking the project state."),
    ).toBeInTheDocument();

    const toolLabel = await screen.findByText("Reading files");
    expect(thinkingDetails).not.toContainElement(toolLabel);
    expect(toolLabel.closest(".agent-tool-stack")).toBeTruthy();

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "message.complete",
          session_id: "runtime-session-2",
          payload: { text: "Done." },
        });
      }
    });

    const thoughtDetails = (await screen.findByText("Thought")).closest("details");
    expect(thoughtDetails).toHaveClass("agent-reasoning");
    expect(thoughtDetails).not.toContainElement(toolLabel);
    expect(await screen.findByText("Done.")).toBeInTheDocument();
  });

  it("does not force the transcript to the bottom while subagent progress streams", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "browse the web for recent launch details",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "browse the web for recent launch details",
      }),
    );
    expect(await screen.findByText("browse the web for recent launch details")).toBeInTheDocument();

    const scroller = document.querySelector(".agent-scroll") as HTMLElement;
    const scrollTo = vi.fn();
    Object.defineProperty(scroller, "clientHeight", {
      configurable: true,
      value: 320,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      configurable: true,
      value: 1600,
    });
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      value: 240,
      writable: true,
    });
    Object.defineProperty(scroller, "scrollTo", {
      configurable: true,
      value: scrollTo,
    });
    fireEvent.scroll(scroller);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "subagent.progress",
          session_id: "runtime-session-2",
          payload: {
            subagent_id: "worker-1",
            goal: "Browse source pages",
            text: "Reading search results",
          },
        });
      }
    });

    expect(await screen.findByText("Subagent: Browse source pages")).toBeInTheDocument();
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it("keeps following new output during programmatic smooth scrolling", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "browse the web for release notes",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "browse the web for release notes",
      }),
    );

    const scroller = document.querySelector(".agent-scroll") as HTMLElement;
    const scrollTo = vi.fn();
    Object.defineProperty(scroller, "clientHeight", {
      configurable: true,
      value: 320,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      configurable: true,
      value: 1600,
    });
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      value: 1280,
      writable: true,
    });
    Object.defineProperty(scroller, "scrollTo", {
      configurable: true,
      value: scrollTo,
    });
    fireEvent.scroll(scroller);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "subagent.progress",
          session_id: "runtime-session-2",
          payload: {
            subagent_id: "worker-1",
            goal: "Browse release notes",
            text: "Reading first source",
          },
        });
      }
    });
    await screen.findByText("Reading first source");
    expect(scrollTo).toHaveBeenCalledTimes(1);

    Object.defineProperty(scroller, "scrollHeight", {
      configurable: true,
      value: 2000,
    });
    scroller.scrollTop = 1460;
    fireEvent.scroll(scroller);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "subagent.progress",
          session_id: "runtime-session-2",
          payload: {
            subagent_id: "worker-1",
            goal: "Browse release notes",
            text: "Reading another source",
          },
        });
      }
    });

    await screen.findByText(/Reading another source/);
    // Output growing inside the same turn is followed too, with a direct
    // assignment once a frame rather than a smooth scroll restarted per frame.
    await waitFor(() => expect(scroller.scrollTop).toBe(2000));
    expect(scrollTo).toHaveBeenCalledTimes(1);
  });

  it("does not pull the transcript back down after scrollbar scrolling", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "browse the web for release notes",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "browse the web for release notes",
      }),
    );

    const scroller = document.querySelector(".agent-scroll") as HTMLElement;
    const scrollTo = vi.fn();
    Object.defineProperty(scroller, "clientHeight", {
      configurable: true,
      value: 320,
    });
    Object.defineProperty(scroller, "scrollHeight", {
      configurable: true,
      value: 1600,
    });
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      value: 1280,
      writable: true,
    });
    Object.defineProperty(scroller, "scrollTo", {
      configurable: true,
      value: scrollTo,
    });
    fireEvent.scroll(scroller);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "subagent.progress",
          session_id: "runtime-session-2",
          payload: {
            subagent_id: "worker-1",
            goal: "Browse release notes",
            text: "Reading first source",
          },
        });
      }
    });
    await screen.findByText("Reading first source");
    expect(scrollTo).toHaveBeenCalledTimes(1);

    scroller.scrollTop = 900;
    fireEvent.scroll(scroller);

    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "subagent.progress",
          session_id: "runtime-session-2",
          payload: {
            subagent_id: "worker-1",
            goal: "Browse release notes",
            text: "Reading while the user reviews earlier output",
          },
        });
      }
    });

    await screen.findByText(/Reading while the user reviews earlier output/);
    expect(scrollTo).toHaveBeenCalledTimes(1);
  });

  it("explains a pending approval before the user chooses", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "run the build",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "run the build",
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "approval.request",
          session_id: "runtime-session-2",
          payload: {
            request_id: "approval-1",
            description: "Security scan requires approval.",
            command: "npm run build",
            allow_permanent: true,
          },
        });
      }
    });

    expect(await screen.findByText("Approval required")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Explain first" }));

    // The explanation comes from the generation model, scoped to this
    // request — not canned copy.
    expect(mocks.explainAgentApproval).toHaveBeenCalledWith({
      description: "Security scan requires approval.",
      command: "npm run build",
    });
    expect(
      await screen.findByText(
        "This deletes the build folder, then rebuilds the project from scratch.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByText(/Approve once allows only this request/)).toBeInTheDocument();
    expect(
      screen.getByText(/Always allows matching requests until the agent restarts/),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Hide explanation" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve once" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Always" })).toBeEnabled();
    // Asking for an explanation never answers the approval.
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("approval.respond", expect.anything());

    // Reopening reuses the cached answer instead of paying for another call.
    await user.click(screen.getByRole("button", { name: "Hide explanation" }));
    await user.click(screen.getByRole("button", { name: "Explain first" }));
    expect(
      await screen.findByText(
        "This deletes the build folder, then rebuilds the project from scratch.",
      ),
    ).toBeInTheDocument();
    expect(mocks.explainAgentApproval).toHaveBeenCalledTimes(1);
  });

  it("retires a pending approval and explains when its runtime session is gone", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now(), prompt: "run the build" }),
    );
    // The runtime that asked for the approval has ended: answering it makes the
    // gateway reply 404 "Session not found" (the wire error the bridge builds).
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (method === "approval.respond") {
        return Promise.reject(
          new Error('Hermes API returned 404 Not Found: {"detail":"Session not found"}'),
        );
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "run the build",
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "approval.request",
          session_id: "runtime-session-2",
          payload: {
            request_id: "approval-gone",
            description: "Security scan requires approval.",
            command: "npm run build",
            allow_permanent: true,
          },
        });
      }
    });

    expect(await screen.findByText("Approval required")).toBeInTheDocument();
    // The event registered a "Needs you" row for this request.
    expect(
      pendingActionStore.openRecords().some((record) => record.requestId === "approval-gone"),
    ).toBe(true);

    await user.click(screen.getByRole("button", { name: "Approve once" }));

    // The request can never be answered now, so June retires the dead-end card
    // (the "Needs you" row and the inline prompt) instead of leaving a "Respond"
    // that 404s. Before the fix this record lingered after the failed respond.
    await waitFor(() =>
      expect(
        pendingActionStore.openRecords().some((record) => record.requestId === "approval-gone"),
      ).toBe(false),
    );
    // The raw "Hermes API returned 404 ... Session not found" wire error is
    // never surfaced to the user.
    expect(screen.queryByText(/Hermes API returned 404/)).toBeNull();
  });

  it("resumes the runtime to load usage when the cached session is gone", async () => {
    const user = userEvent.setup();
    let resumeCount = 0;
    mocks.gatewayRequest.mockImplementation((method: string, params?: { session_id?: string }) => {
      if (method === "session.resume") {
        resumeCount += 1;
        // First resume serves the send flow; the second is the usage retry
        // after the cached runtime reports "session not found".
        return Promise.resolve({
          session_id: resumeCount === 1 ? "runtime-stale" : "runtime-fresh",
        });
      }
      if (method === "session.usage") {
        if (params?.session_id === "runtime-fresh") {
          return Promise.resolve({
            model: "zai-org-glm-5-2",
            context_used: 100,
            context_max: 1000,
          });
        }
        return Promise.reject(new Error("session not found"));
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    // Send into the existing session so it caches a (soon-stale) runtime id.
    await user.type(screen.getByRole("textbox"), "do something long");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ session_id: "runtime-stale" }),
      ),
    );

    // Opening Usage hits the stale runtime, gets "session not found", resumes
    // for a fresh runtime, and retries — so the panel renders real metrics.
    await user.click(screen.getByRole("button", { name: "Session actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Usage" }));

    expect(await screen.findByText("zai-org-glm-5-2")).toBeInTheDocument();
    expect(screen.getByText("100 / 1,000 (10%)")).toBeInTheDocument();
    expect(resumeCount).toBe(2);
  });

  it("falls back to static copy when the explanation call fails", async () => {
    const user = userEvent.setup();
    mocks.explainAgentApproval.mockRejectedValue(new Error("offline"));
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "run the build",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "run the build",
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "approval.request",
          session_id: "runtime-session-2",
          payload: {
            request_id: "approval-1",
            description: "Security scan requires approval.",
            command: "npm run build",
            allow_permanent: true,
          },
        });
      }
    });

    expect(await screen.findByText("Approval required")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Explain first" }));

    expect(
      await screen.findByText(
        "Sub Rosa is paused because this request needs your explicit permission before it can continue.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByText(/Approve once allows only this request/)).toBeInTheDocument();
  });

  it("omits the permanent approval explanation when Always is unavailable", async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "inspect the repo",
      }),
    );

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "inspect the repo",
      }),
    );
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) {
        handler({
          type: "approval.request",
          session_id: "runtime-session-2",
          payload: {
            request_id: "approval-2",
            description: "Repository inspection requires approval.",
            command: "git status",
            allow_permanent: false,
          },
        });
      }
    });

    expect(await screen.findByText("Approval required")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Explain first" }));

    expect(screen.getByText(/Approve once allows only this request/)).toBeInTheDocument();
    expect(
      screen.queryByText(/Always allows matching requests until the agent restarts/),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Always" })).toBeNull();
  });

  it("creates a fresh Hermes session for a New Session prompt when an initial session is selected", async () => {
    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    window.dispatchEvent(
      new CustomEvent(AGENT_NEW_SESSION_EVENT, {
        detail: { prompt: "write a project update" },
      }),
    );

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.create", {
        title: "Summarize Current Page",
        cols: 96,
        model: "zai-org-glm-5-2",
      }),
    );
    expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
      session_id: "runtime-session-2",
      text: "write a project update",
    });
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("prompt.submit", {
      session_id: "runtime-session-1",
      text: "write a project update",
    });
  });

  it("keeps an optimistic Hermes session visible while the persisted list lags", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({
        createdAt: Date.now(),
        prompt: "open the release notes",
      }),
    );
    mocks.listHermesSessions.mockResolvedValue([existingSession]);

    render(<AgentWorkspace />);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "open the release notes",
      }),
    );

    expect(await screen.findByText("Summarize Current Page")).toBeInTheDocument();
    expect(screen.getByText("open the release notes")).toBeInTheDocument();
  });

  it("clears a working session the runtime is no longer running", async () => {
    // A recent trailing user message with no reply resumes the session as
    // working on mount — the exact state a dead run (provider failure, app
    // quit mid-turn) leaves behind.
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "still waiting on this",
        timestamp: new Date().toISOString(),
      },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") {
        return Promise.resolve({ sessions: [] });
      }
      return Promise.resolve({});
    });

    // The whole flow runs under fake timers so the working-gated poll's
    // interval is created on the fake clock and can be advanced.
    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(screen.getByText("Thinking…")).toBeInTheDocument();

      // Two reconcile polls: the first miss is tolerated (a fresh submit can
      // race the runtime registering), the second clears the activity.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });
      expect(screen.getByText("Thinking…")).toBeInTheDocument();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });

      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.active_list", {});
      expect(screen.queryByText("Thinking…")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a session working while the runtime reports it live", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "long running task",
        timestamp: new Date().toISOString(),
      },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") {
        return Promise.resolve({
          sessions: [
            {
              id: "runtime-session-1",
              session_key: "session-1",
              status: "working",
            },
          ],
        });
      }
      return Promise.resolve({});
    });

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(screen.getByText("Thinking…")).toBeInTheDocument();

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });

      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.active_list", {});
      expect(screen.getByText("Thinking…")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  // ADR-0016. An agent loop persists an assistant row at every step (Hermes
  // seals mid-turn commentary as its own message, and each tool-calling step
  // writes one), so the app used to read "the model has answered" as "the turn
  // is over" a couple of seconds into any tool-using turn: the stop button
  // reverted to send, the menu-bar status announced "finished", and the
  // interrupted notice rendered over a turn that then carried on. The runtime's
  // session.active_list is the authority now.
  const midTurnLoopMessages = () => [
    {
      id: "m1",
      role: "user",
      content: "run the benchmark",
      timestamp: new Date().toISOString(),
    },
    {
      id: "m2",
      role: "assistant",
      content: "Le run est toujours en cours.",
      timestamp: new Date().toISOString(),
    },
    {
      id: "m3",
      role: "assistant",
      content: "",
      tool_calls: [{ id: "t1", type: "function", function: { name: "terminal", arguments: "{}" } }],
      timestamp: new Date().toISOString(),
    },
    {
      id: "t1",
      role: "tool",
      tool_call_id: "t1",
      content: "40/117 appels lancés",
      timestamp: new Date().toISOString(),
    },
  ];

  const INTERRUPTED_NOTICE = /This turn stopped before it finished/;

  it("keeps a turn running while its loop persists mid-turn rows", async () => {
    // First load arms the run (recent trailing user prompt); every later poll
    // returns the loop mid-flight.
    mocks.listHermesSessionMessages.mockResolvedValueOnce([midTurnLoopMessages()[0]]);
    mocks.listHermesSessionMessages.mockResolvedValue(midTurnLoopMessages());
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") {
        return Promise.resolve({
          sessions: [{ id: "runtime-session-1", session_key: "session-1", status: "working" }],
        });
      }
      return Promise.resolve({});
    });

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();

      // Three polls: well past the two-miss budget that would have settled it.
      for (let poll = 0; poll < 3; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }

      expect(screen.getByText("Le run est toujours en cours.")).toBeInTheDocument();
      // Still running: stop still owns the send slot, and no notice claims the
      // turn died.
      expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();
      expect(screen.queryByLabelText("Send message")).toBeNull();
      expect(screen.queryByText(INTERRUPTED_NOTICE)).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("settles a mid-loop turn the runtime is no longer running, and flags it", async () => {
    // The other half of the rule: the same transcript, but the runtime says the
    // session is gone — a genuinely dead turn (ADR-0012) must still surface.
    mocks.listHermesSessionMessages.mockResolvedValueOnce([midTurnLoopMessages()[0]]);
    mocks.listHermesSessionMessages.mockResolvedValue(midTurnLoopMessages());
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") return Promise.resolve({ sessions: [] });
      return Promise.resolve({});
    });

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();

      for (let poll = 0; poll < 3; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }

      expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull();
      expect(screen.getByText(INTERRUPTED_NOTICE)).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("settles a finished turn from the transcript when the runtime cannot be reached", async () => {
    // Degraded path: no ground truth this tick, so the transcript decides — but
    // only for a shape it can prove is closed (a plain assistant answer).
    mocks.listHermesSessionMessages.mockResolvedValueOnce([midTurnLoopMessages()[0]]);
    mocks.listHermesSessionMessages.mockResolvedValue([
      ...midTurnLoopMessages(),
      {
        id: "m4",
        role: "assistant",
        content: "Le benchmark est terminé.",
        timestamp: new Date().toISOString(),
      },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") return Promise.reject(new Error("gateway down"));
      return Promise.resolve({});
    });

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();

      // The fallback reads the transcript the previous poll applied, so it
      // settles a tick after the answer lands rather than within the same one.
      for (let poll = 0; poll < 3; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }

      expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull();
      expect(screen.queryByText(INTERRUPTED_NOTICE)).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a dangling tool call running when the runtime cannot be reached", async () => {
    // Same degraded path, mid-loop shape: unprovable, so the run is left alone
    // until the runtime can be asked again.
    mocks.listHermesSessionMessages.mockResolvedValueOnce([midTurnLoopMessages()[0]]);
    mocks.listHermesSessionMessages.mockResolvedValue(midTurnLoopMessages());
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.active_list") return Promise.reject(new Error("gateway down"));
      return Promise.resolve({});
    });

    vi.useFakeTimers();
    try {
      render(<AgentWorkspace />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });

      for (let poll = 0; poll < 3; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }

      expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  // ADR-0016 addendum. June is no longer the only thing that starts a turn: the
  // gateway's notification poller chains one when a background process
  // finishes, the goal loop continues one after its post-turn judge, and a
  // routine runs one on a schedule. The live subscription used to be dropped on
  // the first terminal frame, so every gateway-initiated turn ran invisibly.
  const emitGatewayEvent = (event: Record<string, unknown>) => {
    act(() => {
      for (const handler of mocks.gatewayEventHandlers) handler(event);
    });
  };

  /** A terminal frame schedules a session refresh 300ms later, and gateway
   * recovery ends with a fire-and-forget one. Let them land inside the test
   * that caused them instead of in the next test's mock counters. */
  const flushDeferredSessionWork = () =>
    act(() => new Promise((resolve) => setTimeout(resolve, 350)));

  const sendFirstTurn = async (user: ReturnType<typeof userEvent.setup>, text: string) => {
    await user.type(await screen.findByRole("textbox"), text);
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text,
      }),
    );
  };

  it("does not end a turn when a background process finishes", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();

    // A background process completing is the opposite of an ending — it is what
    // wakes the agent back up.
    emitGatewayEvent({
      type: "background.complete",
      session_id: "runtime-session-1",
      payload: { handle: "bg-1" },
    });

    expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();
    expect(screen.queryByText(/June received/)).toBeNull();
    await flushDeferredSessionWork();
  });

  it("streams a turn the gateway starts on its own after the previous one ended", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");

    // June parked the batch in a background process and ended its turn.
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());

    // The process finishes; the gateway chains a fresh turn with its output.
    // Nothing in the app asked for it, and nothing re-attached a listener.
    emitGatewayEvent({
      type: "background.complete",
      session_id: "runtime-session-1",
      payload: { handle: "bg-1" },
    });
    emitGatewayEvent({
      type: "message.start",
      session_id: "runtime-session-1",
    });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Le benchmark est terminé." },
    });

    expect(await screen.findByText("Le benchmark est terminé.")).toBeInTheDocument();
    // And the session reads as working again, so stop is available and the poll
    // is armed for the rest of the chained turn.
    expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument();
    await flushDeferredSessionWork();
  });

  it("reconnects an idle session's subscription after a socket drop", async () => {
    // A dropped socket used to be recovered only for visibly-working sessions.
    // Now that an idle session can still be handed a turn by the gateway, one
    // that is merely waiting on a background process must get its subscription
    // back too — otherwise the chained turn arrives at a closed socket.
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());

    mocks.gatewayRequest.mockClear();
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 50));
    });

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.resume", {
        session_id: "session-1",
        cols: 96,
      }),
    );

    // And the re-attached subscription carries the chained turn.
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Reprise après la coupure." },
    });
    expect(await screen.findByText("Reprise après la coupure.")).toBeInTheDocument();
    await flushDeferredSessionWork();
  });

  it("shows a turn the gateway started on its own once, when its stored copy arrives", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    const askedAt = new Date().toISOString();
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
    // A finished background job: the gateway runs a turn of its own. Hermes
    // stores its prompt before its first frame; the fetch that follows the
    // frame places the turn on it.
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "run the benchmark", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "Started.", timestamp: askedAt },
      { id: "m3", role: "user", content: "Background job finished.", timestamp: askedAt },
      { id: "m4", role: "assistant", content: "The benchmark is done.", timestamp: askedAt },
    ]);
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "The benchmark is done." },
    });
    emitGatewayEvent({
      type: "message.complete",
      session_id: "runtime-session-1",
      payload: { text: "The benchmark is done.", status: "complete" },
    });
    await waitFor(() => expect(screen.getAllByText("The benchmark is done.")).toHaveLength(1));
    await waitFor(() => expect(screen.getByText("Background job finished.")).toBeInTheDocument());
    await flushDeferredSessionWork();
    expect(screen.getAllByText("The benchmark is done.")).toHaveLength(1);
  });

  it("ends an idle session's cut turn when the gateway comes back", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    const askedAt = new Date().toISOString();
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
    // The gateway carries on with the session on its own, then drops before
    // the turn's terminal frame; Hermes finished it and stored it.
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Benchmark do" },
    });
    expect(await screen.findByText("Benchmark do")).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "run the benchmark", timestamp: askedAt },
      { id: "m4", role: "assistant", content: "Benchmark done.", timestamp: askedAt },
    ]);

    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 50));
    });

    // The turn is over: no row keeps running, and the stored reply shows once.
    await waitFor(() => expect(screen.getAllByText("Benchmark done.")).toHaveLength(1));
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).toBeNull(),
    );
    await flushDeferredSessionWork();
  });

  // Live turns across a send. The runtime this app ships streams
  // `message.delta` as `{ text }` with no message id (Hermes 0.19 `_stream`),
  // so these tests use that shape. The live buffer for a session used to be
  // dropped only when a later transcript fetch showed a reply after the user's
  // latest message: a finished turn whose one post-turn fetch came back stale
  // survived into the next send, was restamped with the new prompt's time, and
  // then rendered twice once the stored copy arrived.
  const timelineOf = () => {
    const timeline = document.querySelector(".agent-timeline");
    if (!(timeline instanceof HTMLElement)) throw new Error("no timeline");
    return timeline;
  };
  const precedes = (first: Element, second: Element) =>
    Boolean(first.compareDocumentPosition(second) & Node.DOCUMENT_POSITION_FOLLOWING);
  const streamReply = (text: string) => {
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    const middle = Math.ceil(text.length / 2);
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: text.slice(0, middle) },
    });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: text.slice(middle) },
    });
    emitGatewayEvent({
      type: "message.complete",
      session_id: "runtime-session-1",
      payload: { text },
    });
  };

  it("shows a finished reply once, above the next message, when its refresh came back stale", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    // Every fetch after the turn sees only the prompt: the reply is not stored
    // yet.
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
    ]);
    streamReply("First answer.");
    expect(await screen.findByText("First answer.")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());

    // The user asks again right away. By now the store has caught up.
    await user.type(screen.getByRole("textbox"), "second question");
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "First answer.", timestamp: askedAt },
    ]);
    const fetchesBeforeSend = mocks.listHermesSessionMessages.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "second question",
      }),
    );
    // Let the stored transcript land (the send asks for it; the working poll
    // would too, later).
    await waitFor(
      () =>
        expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(
          fetchesBeforeSend,
        ),
      { timeout: 4000 },
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));

    const timeline = timelineOf();
    const answers = within(timeline).getAllByText("First answer.");
    expect(answers).toHaveLength(1);
    const second = within(timeline).getByText("second question");
    expect(precedes(answers[0] as Element, second)).toBe(true);
    await flushDeferredSessionWork();
  }, 10000);

  it("retries the refresh after a turn until the stored reply shows up, then stops", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
    ]);
    const fetchesBeforeReply = mocks.listHermesSessionMessages.mock.calls.length;
    streamReply("Streamed reply.");
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());

    // The first post-turn fetch comes back before the reply is stored...
    await waitFor(() =>
      expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(fetchesBeforeReply),
    );
    // ...and the store catches up just after it.
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "Streamed reply.", timestamp: askedAt },
    ]);

    // A retry picks it up, and the stored copy replaces the live one: the
    // reply is shown once, word for word. (A stored copy that does not
    // contain the streamed reply never replaces it: chat-live-settle.test.ts.)
    const fetchesBeforeCatchUp = mocks.listHermesSessionMessages.mock.calls.length;
    await waitFor(
      () =>
        expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(
          fetchesBeforeCatchUp,
        ),
      { timeout: 2500 },
    );
    await waitFor(() => expect(screen.getAllByText("Streamed reply.")).toHaveLength(1));

    // Once the stored reply is seen, the retries stop.
    await act(() => new Promise((resolve) => setTimeout(resolve, 300)));
    const fetchesAfterCatchUp = mocks.listHermesSessionMessages.mock.calls.length;
    await act(() => new Promise((resolve) => setTimeout(resolve, 2300)));
    expect(mocks.listHermesSessionMessages.mock.calls.length).toBe(fetchesAfterCatchUp);
  }, 10000);

  it("reads each fetch against where the frames stood when it left", async () => {
    // A fetch answers with the transcript as it was when it left, so it is
    // settled against where the protocol stood then (its mark), not when it
    // answers. A goal's turn the gateway starts names no prompt: read against
    // the wrong place, it is put on the previous prompt or on none, and its
    // stored rows are drawn a second time.
    const user = userEvent.setup();
    let transcript: Record<string, unknown>[] = [];
    const answers: (() => void)[] = [];
    mocks.listHermesSessionMessages.mockImplementation(() => {
      const asItWas = transcript;
      return new Promise((resolve) => answers.push(() => resolve(asItWas)));
    });
    const answerAll = async () => {
      await act(async () => {
        for (const answer of answers.splice(0)) answer();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };
    render(<AgentWorkspace initialSession={existingSession} />);
    await answerAll();
    await sendFirstTurn(user, "first question");
    // Hermes stores the prompt once it is sent (dated before the send, a
    // slow render would leave it unmatched to its pending row).
    const at = new Date().toISOString();
    await answerAll();
    const prompt = { id: "m1", role: "user", content: "first question", timestamp: at };
    const answered = { id: "m2", role: "assistant", content: "Answer A.", timestamp: at };
    transcript = [prompt, answered];
    const before = answers.length;
    streamReply("Answer A.");
    // The fetch after the reply leaves, and has not answered when the goal's
    // turn starts and shows its first step.
    await waitFor(() => expect(answers.length).toBeGreaterThan(before));
    const goal = {
      id: "m3",
      role: "user",
      content:
        "[Continuing toward your standing goal]\nGoal: answer.\n\nContinue working toward this goal.",
      timestamp: at,
    };
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    transcript = [prompt, answered, goal];
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Step one." },
    });
    await answerAll();
    transcript = [
      prompt,
      answered,
      goal,
      {
        id: "m4",
        role: "assistant",
        content: "Step one.",
        tool_calls: [{ id: "call_9", function: { name: "read_file", arguments: "{}" } }],
        timestamp: at,
      },
      { id: "m5", role: "tool", tool_call_id: "call_9", content: "ok", timestamp: at },
      { id: "m6", role: "assistant", content: "Done.", timestamp: at },
    ];
    emitGatewayEvent({
      type: "message.interim",
      session_id: "runtime-session-1",
      payload: { text: "Step one.", already_streamed: true },
    });
    emitGatewayEvent({
      type: "tool.start",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_9", name: "read_file" },
    });
    emitGatewayEvent({
      type: "tool.complete",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_9", name: "read_file", result: "ok" },
    });
    const beforeEnd = answers.length;
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "\n\nDone." },
    });
    emitGatewayEvent({
      type: "message.complete",
      session_id: "runtime-session-1",
      payload: { text: "Done.", status: "complete" },
    });
    // Before any fetch answers again: the goal's turn ran under its own
    // prompt, not the earlier one, whose reply stays drawn.
    expect(screen.getAllByText("Answer A.")).toHaveLength(1);
    expect(screen.getAllByText("Done.")).toHaveLength(1);
    await waitFor(() => expect(answers.length).toBeGreaterThan(beforeEnd));
    await answerAll();
    await flushDeferredSessionWork();
    await answerAll();

    // Each reply once: the stored copy and the live one are the same turn,
    // and the live frames went with it (the retries stop).
    expect(screen.getAllByText("Answer A.")).toHaveLength(1);
    expect(screen.getAllByText("Step one.")).toHaveLength(1);
    expect(screen.getAllByText("Done.")).toHaveLength(1);
    const settledAt = mocks.listHermesSessionMessages.mock.calls.length;
    await act(() => new Promise((resolve) => setTimeout(resolve, 1200)));
    expect(mocks.listHermesSessionMessages.mock.calls.length).toBe(settledAt);
  }, 10000);

  it("settles a goal turn the resume held on the fetch the recovery starts once they play", async () => {
    // The gateway drops; while its resume is answered, a goal's turn runs
    // whole and the next one starts (their frames held). The fetches that
    // left meanwhile found nothing of it; the recovery's own, which leaves
    // once the frames have played, settles the finished turn.
    const user = userEvent.setup();
    let transcript: Record<string, unknown>[] = [];
    const answers: (() => void)[] = [];
    mocks.listHermesSessionMessages.mockImplementation(() => {
      const asItWas = transcript;
      return new Promise((resolve) => answers.push(() => resolve(asItWas)));
    });
    const answer = async (pick: (() => void)[]) => {
      await act(async () => {
        for (const one of pick) one();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };
    render(<AgentWorkspace initialSession={existingSession} />);
    await answer(answers.splice(0));
    await sendFirstTurn(user, "first question");
    const at = new Date().toISOString();
    const goal = (id: string) => ({
      id,
      role: "user",
      content:
        "[Continuing toward your standing goal]\nGoal: answer.\n\nContinue working toward this goal.",
      timestamp: at,
    });
    transcript = [
      { id: "m1", role: "user", content: "first question", timestamp: at },
      { id: "m2", role: "assistant", content: "Answer A.", timestamp: at },
    ];
    streamReply("Answer A.");
    await waitFor(() => expect(answers.length).toBeGreaterThan(0));
    await answer(answers.splice(0));
    await flushDeferredSessionWork();
    await answer(answers.splice(0));
    let resumed: (value: unknown) => void = () => {};
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return new Promise((resolve) => {
          resumed = resolve;
        });
      }
      return Promise.resolve({});
    });
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    // Held: a goal's turn, whole, then the next one's start.
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Kappa." },
    });
    emitGatewayEvent({
      type: "message.complete",
      session_id: "runtime-session-1",
      payload: { text: "Kappa.", status: "complete" },
    });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    await act(() => new Promise((resolve) => setTimeout(resolve, 350)));
    // What left meanwhile answers with nothing of it.
    await answer(answers.splice(0));
    transcript = [
      ...transcript,
      goal("m3"),
      { id: "m4", role: "assistant", content: "Kappa.", timestamp: at },
      goal("m5"),
    ];
    const beforeRelease = answers.length;
    await act(async () => {
      resumed({ session_id: "runtime-session-1", running: false, message_count: 2 });
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Lambda" },
    });
    await waitFor(() => expect(answers.length).toBeGreaterThan(beforeRelease));
    // Only the recovery's fetch answers.
    await answer(answers.splice(beforeRelease, 1));
    expect(screen.getAllByText("Kappa.")).toHaveLength(1);
    expect(screen.getByText("Lambda")).toBeInTheDocument();
    await answer(answers.splice(0));
    await flushDeferredSessionWork();
    await answer(answers.splice(0));
  }, 10000);

  it("settles a finished goal turn on the fetch a chained turn's start asks for", async () => {
    // The gateway drops mid-reply; the resume says that turn still runs, and
    // its end is lost. A goal's turn then runs whole, unseen by any fetch.
    // The next turn's start drops the first reply (stored by then) and asks
    // for a fetch (`keepLiveFrames`): that fetch settles the goal's turn it
    // now holds too, or its reply draws twice until a later one.
    const user = userEvent.setup();
    let transcript: Record<string, unknown>[] = [];
    const pending: (() => void)[] = [];
    mocks.listHermesSessionMessages.mockImplementation(
      () => new Promise((resolve) => pending.push(() => resolve(transcript))),
    );
    const answer = async (pick: (() => void)[]) => {
      await act(async () => {
        for (const one of pick) one();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };
    render(<AgentWorkspace initialSession={existingSession} />);
    await answer(pending.splice(0));
    await sendFirstTurn(user, "first question");
    await answer(pending.splice(0));
    const at = new Date().toISOString();
    const goalText =
      "[Continuing toward your standing goal]\nGoal: answer.\n\nContinue working toward this goal.";
    const goal = (id: string) => ({ id, role: "user", content: goalText, timestamp: at });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Answer" },
    });
    let resumed: (value: unknown) => void = () => {};
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return new Promise((resolve) => {
          resumed = resolve;
        });
      }
      return Promise.resolve({});
    });
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    await answer(pending.splice(0));
    // The resume: the first turn still runs.
    await act(async () => {
      resumed({
        session_id: "runtime-session-1",
        running: true,
        message_count: 1,
        inflight: { user: "first question", assistant: "Answer", streaming: true },
      });
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    // Hermes stored its reply; its end is lost. The recovery's fetch finds
    // the reply while the turn still runs.
    transcript = [
      { id: "m1", role: "user", content: "first question", timestamp: at },
      { id: "m2", role: "assistant", content: "Answer A.", timestamp: at },
    ];
    await answer(pending.splice(0));
    // The goal's turn, whole.
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Kappa." },
    });
    emitGatewayEvent({
      type: "message.complete",
      session_id: "runtime-session-1",
      payload: { text: "Kappa.", status: "complete" },
    });
    const goalFetches = pending.splice(0);
    transcript = [
      ...transcript,
      goal("m3"),
      { id: "m4", role: "assistant", content: "Kappa.", timestamp: at },
      goal("m5"),
    ];
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    const keeping = pending.splice(0);
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Lambda" },
    });
    expect(keeping).toHaveLength(1);
    // Only the fetch the next turn's start asked for answers.
    await answer(keeping);
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    expect(screen.getAllByText("Kappa.")).toHaveLength(1);
    expect(screen.getByText("Lambda")).toBeInTheDocument();
    await answer([...goalFetches, ...pending.splice(0)]);
    await flushDeferredSessionWork();
    await answer(pending.splice(0));
  }, 10000);

  // A tool turn on a dropped file, the session polled at every step as the
  // runtime reports it working; Hermes stores the prompt as `stored` makes it.
  const turnOnDroppedFile = async (path: string, stored: (submitted: string) => string) => {
    const user = userEvent.setup();
    let transcript: Record<string, unknown>[] = [];
    mocks.listHermesSessionMessages.mockImplementation(async () => transcript);
    const previous = mocks.gatewayRequest.getMockImplementation();
    mocks.gatewayRequest.mockImplementation((method: string, params?: unknown) =>
      method === "session.active_list"
        ? Promise.resolve({
            sessions: [{ id: "runtime-session-1", session_key: "session-1", status: "working" }],
          })
        : previous
          ? previous(method, params)
          : Promise.resolve({}),
    );
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );
    mocks.eventHandlers.get("tauri://drag-drop")?.({ payload: { paths: [path] } });
    expect(await screen.findByText(path.split("/").at(-1) as string)).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "Résume la note.");
    const send = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(send).not.toBeDisabled());
    await user.click(send);
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: expect.stringContaining("Attached files copied") }),
      ),
    );
    const submitted = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    )?.[1] as {
      text: string;
      session_id: string;
    };
    const sid = submitted.session_id;
    const at = new Date().toISOString();
    const comm = "Je vais lire le fichier note.md pour voir.";
    const fin = "Voici le résumé, en trois points.";
    const seen = () => {
      const body = document.body.textContent ?? "";
      const count = (text: string) => body.split(text).length - 1;
      return { comment: count(comm), prompt: count("Résume la note."), reply: count(fin) };
    };
    const polled = async () => {
      const before = mocks.listHermesSessionMessages.mock.calls.length;
      await waitFor(
        () => expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(before + 1),
        { timeout: 8000 },
      );
      await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
      return seen();
    };
    const steps: ReturnType<typeof seen>[] = [];
    emitGatewayEvent({ type: "message.start", session_id: sid });
    transcript = [{ id: "m1", role: "user", content: stored(submitted.text), timestamp: at }];
    steps.push(await polled());
    for (const piece of ["Je vais ", "lire le ", "fichier ", "note.md ", "pour voir."]) {
      emitGatewayEvent({ type: "message.delta", session_id: sid, payload: { text: piece } });
    }
    emitGatewayEvent({
      type: "message.interim",
      session_id: sid,
      payload: { text: comm, already_streamed: true },
    });
    transcript = [
      ...transcript,
      {
        id: "m2",
        role: "assistant",
        content: comm,
        timestamp: at,
        tool_calls: [
          { id: "call_1", type: "function", function: { name: "read_file", arguments: "{}" } },
        ],
      },
    ];
    emitGatewayEvent({
      type: "tool.start",
      session_id: sid,
      payload: { tool_id: "call_1", name: "read_file" },
    });
    steps.push(await polled());
    emitGatewayEvent({
      type: "tool.complete",
      session_id: sid,
      payload: { tool_id: "call_1", name: "read_file", result: "ok" },
    });
    transcript = [
      ...transcript,
      { id: "m3", role: "tool", content: "ok", timestamp: at, tool_call_id: "call_1" },
    ];
    emitGatewayEvent({
      type: "message.delta",
      session_id: sid,
      payload: { text: "\n\nVoici le résumé" },
    });
    steps.push(await polled());
    emitGatewayEvent({
      type: "message.delta",
      session_id: sid,
      payload: { text: ", en trois points." },
    });
    transcript = [...transcript, { id: "m4", role: "assistant", content: fin, timestamp: at }];
    emitGatewayEvent({
      type: "message.complete",
      session_id: sid,
      payload: { text: fin, status: "complete" },
    });
    mocks.gatewayRequest.mockImplementation((method: string, params?: unknown) =>
      method === "session.active_list"
        ? Promise.resolve({ sessions: [] })
        : previous
          ? previous(method, params)
          : Promise.resolve({}),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 1500)));
    steps.push(seen());
    return steps;
  };

  it("draws an image a model sees once, as Hermes 0.19 stores it in native mode", async () => {
    // build_native_content_parts and _flush_messages_to_session_db: the text,
    // a hint per image, then "[screenshot]" per image.
    mockGlmCapabilities(["functionCalling", "supportsVision"]);
    const steps = await turnOnDroppedFile(
      "/Users/alex/Desktop/capture.png",
      (submitted) =>
        `${submitted}\n\n[Image attached at: /Users/alex/Library/Application Support/Sub Rosa/hermes/workspace/uploads/capture.png]\n[screenshot]`,
    );
    expect(mocks.gatewayRequest).toHaveBeenCalledWith("image.attach_bytes", expect.anything());
    for (const step of steps) {
      expect(step.prompt).toBe(1);
      expect(step.comment).toBeLessThanOrEqual(1);
      expect(step.reply).toBeLessThanOrEqual(1);
    }
    expect(steps.at(-1)).toEqual({ comment: 1, prompt: 1, reply: 1 });
    expect(screen.queryByText(/Image attached at/)).toBeNull();
  }, 45000);

  it("settles a finished turn on the fetch selecting its session makes", async () => {
    // A reply whose stored copy no fetch has brought yet (they are still in
    // flight); the person opens another conversation and comes back. The
    // fetch that selecting it makes holds the reply: the turn's frames go,
    // and the stored copy (the last reply, which can be regenerated) shows.
    const user = userEvent.setup();
    const secondSession = {
      ...existingSession,
      id: "session-2",
      title: "Second session",
      preview: "Second preview",
      last_active: "2026-06-04T12:05:00Z",
    };
    mocks.listHermesSessions.mockResolvedValue([existingSession, secondSession]);
    let transcript: Record<string, unknown>[] = [];
    const pending: { id: string; answer: () => void }[] = [];
    mocks.listHermesSessionMessages.mockImplementation(
      (id: string) =>
        new Promise((resolve) =>
          pending.push({ id, answer: () => resolve(id === "session-1" ? transcript : []) }),
        ),
    );
    const answer = async (pick: { answer: () => void }[]) => {
      await act(async () => {
        for (const one of pick) one.answer();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };
    const regenerate = () => screen.queryAllByRole("button", { name: /Regenerate/i });
    const { rerender } = render(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await answer(pending.splice(0));
    await sendFirstTurn(user, "first question");
    await answer(pending.splice(0));
    const at = new Date().toISOString();
    streamReply("Answer A.");
    await act(() => new Promise((resolve) => setTimeout(resolve, 1200)));
    const inFlight = pending.splice(0);
    transcript = [
      { id: "m1", role: "user", content: "first question", timestamp: at },
      { id: "m2", role: "assistant", content: "Answer A.", timestamp: at },
    ];
    expect(regenerate()).toHaveLength(0);
    rerender(<AgentWorkspace initialSession={secondSession} />);
    expect(await screen.findByText("Second session")).toBeInTheDocument();
    await answer(pending.splice(0));
    rerender(<AgentWorkspace initialSession={existingSession} />);
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    const selecting = pending.splice(0);
    expect(selecting.map(({ id }) => id)).toEqual(["session-1"]);
    await answer(selecting);
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    expect(regenerate()).toHaveLength(1);
    expect(screen.getAllByText("Answer A.")).toHaveLength(1);
    await answer(inFlight);
  }, 15000);

  it("shows a folder's command as typed, before and after Hermes stores its template", async () => {
    // A trusted folder's command: the bubble shows "/review src", the app
    // submits the template it expands to, and Hermes stores that. The stored
    // copy takes the bubble's place and shows what was typed; the reply is
    // drawn once.
    const template =
      "Relis le code du dossier src et liste les défauts, du plus grave au moins grave.";
    mocks.projectCommand.mockImplementationOnce(async (...args: unknown[]) => {
      const [message, decorate] = args as [string, (text: string) => string];
      return {
        displayContent: decorate(message),
        runtimeContent: decorate(template),
        titleContent: message,
        typedMessage: message,
      };
    });
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    render(<AgentWorkspace initialSession={existingSession} />);
    await user.type(await screen.findByRole("textbox"), "/review src");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: template,
      }),
    );
    expect(screen.getAllByText("/review src")).toHaveLength(1);
    const at = new Date().toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: template, timestamp: at },
      { id: "m2", role: "assistant", content: "Deux défauts graves.", timestamp: at },
    ]);
    streamReply("Deux défauts graves.");
    await flushDeferredSessionWork();
    await waitFor(() => expect(screen.getAllByText("Deux défauts graves.")).toHaveLength(1));
    expect(screen.getAllByText("/review src")).toHaveLength(1);
    expect(screen.queryByText(template)).toBeNull();
  }, 10000);

  it("draws a prompt with a context reference once, as Hermes stores it", async () => {
    // Hermes 0.19 takes `@diff` out of the prompt it stores and adds what it
    // names in an "Attached Context" block: the bubble the send left must
    // give way to that copy, and the reply be drawn once.
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "Compare @diff avec la note.");
    const at = new Date().toISOString();
    streamReply("Deux fichiers changent.");
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content:
          "Compare avec la note.\n\n--- Attached Context ---\n\n🧾 git diff\n```diff\n+ une ligne\n```",
        timestamp: at,
      },
      { id: "m2", role: "assistant", content: "Deux fichiers changent.", timestamp: at },
    ]);
    await flushDeferredSessionWork();
    await waitFor(() => expect(screen.queryByText("Compare @diff avec la note.")).toBeNull());
    expect(screen.getAllByText("Compare avec la note.")).toHaveLength(1);
    expect(screen.getAllByText("Deux fichiers changent.")).toHaveLength(1);
  }, 10000);

  it("shows one version of the reply when the stored copy is worded otherwise", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
    ]);
    const fetchesBeforeReply = mocks.listHermesSessionMessages.mock.calls.length;
    streamReply("Streamed reply.");
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
    await waitFor(() =>
      expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(fetchesBeforeReply),
    );
    // The stored copy does not contain what streamed (cut, rewritten).
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "Stored reply.", timestamp: askedAt },
    ]);
    const fetchesBeforeCopy = mocks.listHermesSessionMessages.mock.calls.length;
    await waitFor(
      () =>
        expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(
          fetchesBeforeCopy + 1,
        ),
      { timeout: 4000 },
    );

    // One version only: the one the person read, word for word.
    expect(screen.getAllByText("Streamed reply.")).toHaveLength(1);
    expect(screen.queryByText("Stored reply.")).toBeNull();
  }, 10000);

  it("ends a turn whose terminal frame never came once the runtime settles it", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      mocks.listHermesSessionMessages.mockResolvedValue([]);
      mocks.gatewayRequest.mockImplementation((method: string) => {
        if (method === "session.resume")
          return Promise.resolve({ session_id: "runtime-session-1" });
        // The runtime has finished: nothing is running any more. It answers
        // after the poll's own fetch has landed, so only the fetch that
        // follows the end can settle the turn.
        if (method === "session.active_list") {
          return new Promise((resolve) => setTimeout(() => resolve({ sessions: [] }), 200));
        }
        return Promise.resolve({});
      });

      render(<AgentWorkspace initialSession={existingSession} />);
      await sendFirstTurn(user, "first question");
      const askedAt = new Date().toISOString();
      // The gateway drops during the reply (the Mac slept): no terminal frame.
      emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
      emitGatewayEvent({
        type: "tool.start",
        session_id: "runtime-session-1",
        payload: { tool_id: "call_7", name: "read_file" },
      });
      emitGatewayEvent({
        type: "message.delta",
        session_id: "runtime-session-1",
        payload: { text: "Here is the summary: thr" },
      });
      expect(await screen.findByText("Here is the summary: thr")).toBeInTheDocument();
      // Hermes finished the turn and stored it, writing its rows after the
      // frames that showed them.
      const writtenAt = new Date(Date.now() + 1000).toISOString();
      mocks.listHermesSessionMessages.mockResolvedValue([
        { id: "m1", role: "user", content: "first question", timestamp: askedAt },
        {
          id: "m2",
          role: "assistant",
          content: "",
          tool_calls: [{ id: "call_7", function: { name: "read_file", arguments: "{}" } }],
          timestamp: writtenAt,
        },
        {
          id: "m3",
          role: "tool",
          tool_call_id: "call_7",
          content: "42 lines read.",
          timestamp: writtenAt,
        },
        {
          id: "m4",
          role: "assistant",
          content: "Here is the summary: three points.",
          timestamp: writtenAt,
        },
      ]);
      // Two polls without the session settle the run (ADR-0016); no third
      // poll runs once it no longer works.
      for (let poll = 0; poll < 2; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
      });
      // The stored reply alone, once: the cut live copy is gone.
      await waitFor(() =>
        expect(screen.getAllByText("Here is the summary: three points.")).toHaveLength(1),
      );
      expect(screen.queryByText("Here is the summary: thr")).toBeNull();
      // Once the runtime said the run was over, the app fetched the stored
      // copy again (no poll runs for a session that no longer works).
      const listCalls = mocks.gatewayRequest.mock.calls
        .map((call, index) => ({
          call,
          order: mocks.gatewayRequest.mock.invocationCallOrder[index],
        }))
        .filter(({ call }) => call[0] === "session.active_list");
      const lastFetch = Math.max(...mocks.listHermesSessionMessages.mock.invocationCallOrder);
      expect(lastFetch).toBeGreaterThan(listCalls.at(-1)?.order ?? Number.POSITIVE_INFINITY);
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).toBeNull();
      // In the turn's own order: the tool step, then the reply (the stored
      // copy replaced the live one, not just drawn above it).
      const toolRow = document.querySelector(".agent-timeline [data-status]");
      const reply = screen.getByText("Here is the summary: three points.");
      expect(toolRow).not.toBeNull();
      expect(
        (toolRow as Element).compareDocumentPosition(reply) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  }, 15000);

  it("ends the turn Stop interrupts: no row keeps running", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "tool.start",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_5", name: "terminal" },
    });
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).not.toBeNull(),
    );
    await user.click(await screen.findByRole("button", { name: "Stop Sub Rosa" }));
    // The listener goes before any terminal frame: the app ends the turn.
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).toBeNull(),
    );
    await flushDeferredSessionWork();
  });

  it("keeps a turn started after a socket drop apart from the turn it cut", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") return Promise.resolve({ session_id: "runtime-session-1" });
      return Promise.resolve({});
    });
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.interim",
      session_id: "runtime-session-1",
      payload: { text: "Reading the note first." },
    });
    emitGatewayEvent({
      type: "tool.start",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_8", name: "read_file" },
    });
    expect(await screen.findByText("Reading the note first.")).toBeInTheDocument();
    // The socket drops; Hermes finishes the turn and its goal loop starts the next.
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      {
        id: "m2",
        role: "assistant",
        content: "Reading the note first.",
        tool_calls: [{ id: "call_8", function: { name: "read_file", arguments: "{}" } }],
        timestamp: askedAt,
      },
      { id: "m3", role: "tool", tool_call_id: "call_8", content: "ok", timestamp: askedAt },
      { id: "m4", role: "assistant", content: "The note has three parts.", timestamp: askedAt },
    ]);
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.resume", expect.anything()),
    );
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Now the second part." },
    });
    expect(await screen.findByText("Now the second part.")).toBeInTheDocument();
    // The cut turn is over: its row no longer runs, its words show once.
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).toBeNull(),
    );
    expect(screen.getAllByText("Reading the note first.")).toHaveLength(1);
    // In its own order: the cut turn's step, then its reply, then the new turn.
    const step = screen.getByText("Reading the note first.");
    const reply = screen.getByText("The note has three parts.");
    await waitFor(() =>
      expect(step.compareDocumentPosition(reply) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy(),
    );
    await flushDeferredSessionWork();
  });

  it("keeps a turn the gateway chained during a socket drop apart from the turn it cut", async () => {
    // The goal loop starts the next turn while the app is disconnected: the
    // cut turn's end and the next turn's opening frames are both lost. The
    // resume says a turn runs, and which (`inflight`, as Hermes 0.19 answers).
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({
          session_id: "runtime-session-1",
          running: true,
          message_count: 4,
          inflight: { user: "[Goal] Keep going.", assistant: "", streaming: true },
        });
      }
      return Promise.resolve({});
    });
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.interim",
      session_id: "runtime-session-1",
      payload: { text: "Checking the sources." },
    });
    emitGatewayEvent({
      type: "tool.start",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_4", name: "read_file" },
    });
    expect(await screen.findByText("Checking the sources.")).toBeInTheDocument();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      {
        id: "m2",
        role: "assistant",
        content: "Checking the sources.",
        tool_calls: [{ id: "call_4", function: { name: "read_file", arguments: "{}" } }],
        timestamp: askedAt,
      },
      { id: "m3", role: "tool", tool_call_id: "call_4", content: "ok", timestamp: askedAt },
      { id: "m4", role: "assistant", content: "Two sources agree.", timestamp: askedAt },
      { id: "m5", role: "user", content: "[Goal] Keep going.", timestamp: askedAt },
    ]);
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.resume", expect.anything()),
    );
    // The next turn goes on, mid-reply, with no `message.start`.
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "Third source found." },
    });
    expect(await screen.findByText("Third source found.")).toBeInTheDocument();
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).toBeNull(),
    );
    expect(screen.getAllByText("Checking the sources.")).toHaveLength(1);
    // The new turn's words sit under the goal's prompt, apart from the cut turn.
    const prompt = await screen.findByText("[Goal] Keep going.");
    const next = screen.getByText("Third source found.");
    expect(prompt.compareDocumentPosition(next) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await flushDeferredSessionWork();
  });

  it("marks a send after a reply not stored yet, so the reply stays above it", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date().toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
    ]);
    streamReply("Answer one.");
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
    await user.type(screen.getByRole("textbox"), "second question");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    // Hermes stores the reply and the next prompt before that turn's first frame.
    const later = new Date(Date.now() + 5000).toISOString();
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "Answer one.", timestamp: askedAt },
      { id: "m3", role: "user", content: "second question", timestamp: later },
    ]);
    await act(() => new Promise((resolve) => setTimeout(resolve, 1300)));
    expect(screen.getAllByText("Answer one.")).toHaveLength(1);
    await flushDeferredSessionWork();
  });

  it("keeps a working session's turn running across a socket drop", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") return Promise.resolve({ session_id: "runtime-session-1" });
      return Promise.resolve({});
    });
    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "tool.start",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_6", name: "terminal" },
    });
    await waitFor(() =>
      expect(
        document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
      ).not.toBeNull(),
    );
    await act(async () => {
      for (const handler of mocks.gatewayCloseHandlers) handler();
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("session.resume", expect.anything()),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    // The turn may well go on: the reconnection ends nothing that is working.
    expect(
      document.querySelector('.agent-timeline .agent-tool-disclosure[data-status="running"]'),
    ).not.toBeNull();
    // And it does: its frames keep one turn.
    emitGatewayEvent({
      type: "tool.complete",
      session_id: "runtime-session-1",
      payload: { tool_id: "call_6", name: "terminal", result: "ok" },
    });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "All done." },
    });
    expect(await screen.findByText("All done.")).toBeInTheDocument();
    expect(screen.getAllByText("All done.")).toHaveLength(1);
    await flushDeferredSessionWork();
  });

  it("does not carry an earlier turn's error into the next one", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const statuses: AgentSessionStatusDetail[] = [];
    const onStatus = (event: Event) => {
      statuses.push((event as CustomEvent<AgentSessionStatusDetail>).detail);
    };
    window.addEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
    const providerFailed = /The model provider could not answer this message/;
    try {
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      mocks.listHermesSessionMessages.mockResolvedValue([]);
      mocks.gatewayRequest.mockImplementation((method: string) => {
        if (method === "session.resume")
          return Promise.resolve({ session_id: "runtime-session-1" });
        // The runtime reports nothing running, so a run whose stream dies is
        // settled by the poll (ADR-0016) rather than by a terminal frame.
        if (method === "session.active_list") return Promise.resolve({ sessions: [] });
        return Promise.resolve({});
      });

      render(<AgentWorkspace initialSession={existingSession} />);
      await sendFirstTurn(user, "first question");
      // The first turn dies on a provider failure. Hermes never stores it, so
      // the live frame is the only record of it.
      emitGatewayEvent({
        type: "error",
        session_id: "runtime-session-1",
        payload: { message: "upstream_provider_failed" },
      });
      expect(await screen.findByText(providerFailed)).toBeInTheDocument();
      await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1000);
      });

      await user.type(screen.getByRole("textbox"), "second question");
      await user.click(screen.getByRole("button", { name: "Send message" }));
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
          session_id: "runtime-session-1",
          text: "second question",
        }),
      );
      // The second turn starts, then its stream dies without a terminal frame.
      emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
      emitGatewayEvent({
        type: "message.delta",
        session_id: "runtime-session-1",
        payload: { text: "Looking into it" },
      });
      expect(await screen.findByText("Looking into it")).toBeInTheDocument();

      // The old failure never renders under the new message.
      const timeline = timelineOf();
      const second = within(timeline).getByText("second question");
      for (const notice of within(timeline).queryAllByText(providerFailed)) {
        expect(precedes(notice, second)).toBe(true);
      }

      // And when the runtime settles the second turn, it is not reported as
      // failed on the strength of the first one's error.
      statuses.length = 0;
      for (let poll = 0; poll < 3; poll += 1) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(2500);
        });
      }
      const settled = statuses.find(
        (detail) => detail.status === "completed" || detail.status === "failed",
      );
      expect(settled?.status).toBe("completed");
    } finally {
      window.removeEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
      vi.useRealTimers();
    }
  }, 15000);

  it.each([
    ["the gateway is not connected", () => new Error("Hermes gateway is not connected.")],
    ["the session is busy", () => new HermesGatewayError("session busy", 4009)],
  ])(
    "keeps the previous turn's failure when the next send is rejected because %s",
    async (_reason, failure) => {
      const user = userEvent.setup();
      const providerFailed = /The model provider could not answer this message/;
      let rejectSubmit = false;
      mocks.listHermesSessionMessages.mockResolvedValue([]);
      mocks.gatewayRequest.mockImplementation((method: string) => {
        if (method === "session.resume")
          return Promise.resolve({ session_id: "runtime-session-1" });
        if (method === "prompt.submit" && rejectSubmit) return Promise.reject(failure());
        return Promise.resolve({});
      });

      render(<AgentWorkspace initialSession={existingSession} />);
      await sendFirstTurn(user, "first question");
      // Hermes never stores a provider failure: this frame is its only record.
      emitGatewayEvent({
        type: "error",
        session_id: "runtime-session-1",
        payload: { message: "upstream_provider_failed" },
      });
      expect(await screen.findByText(providerFailed)).toBeInTheDocument();
      await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());

      rejectSubmit = true;
      await user.type(screen.getByRole("textbox"), "second question");
      await user.click(screen.getByRole("button", { name: "Send message" }));
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
          session_id: "runtime-session-1",
          text: "second question",
        }),
      );
      // The rejected prompt never entered the session, so its bubble goes...
      await waitFor(() => expect(within(timelineOf()).queryByText("second question")).toBeNull());
      // ...and the failure it was sent after is still there to act on.
      expect(within(timelineOf()).getByText(providerFailed)).toBeInTheDocument();
      await flushDeferredSessionWork();
    },
  );

  it("shows a finished reply once when the gateway chains the next turn right after it", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    // Hermes stamps the stored prompt when it writes it, after the send.
    const askedAt = new Date().toISOString();
    const chainedAt = new Date(Date.now() + 1000).toISOString();
    streamReply("Started it in the background.");
    // The store has the finished turn and, just after it, the prompt the
    // gateway chains with the background process's output.
    mocks.listHermesSessionMessages.mockResolvedValue([
      { id: "m1", role: "user", content: "run the benchmark", timestamp: askedAt },
      {
        id: "m2",
        role: "assistant",
        content: "Started it in the background.",
        timestamp: askedAt,
      },
      { id: "m3", role: "user", content: "Process bg-1 finished.", timestamp: chainedAt },
    ]);
    // Chained before any post-turn refresh cleared the finished turn's frames.
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    emitGatewayEvent({
      type: "message.delta",
      session_id: "runtime-session-1",
      payload: { text: "The benchmark is done." },
    });
    expect(await screen.findByText("The benchmark is done.")).toBeInTheDocument();
    const chainedPrompt = await within(timelineOf()).findByText("Process bg-1 finished.");
    await act(() => new Promise((resolve) => setTimeout(resolve, 400)));

    const answers = within(timelineOf()).getAllByText("Started it in the background.");
    expect(answers).toHaveLength(1);
    expect(precedes(answers[0] as Element, chainedPrompt)).toBe(true);
    await flushDeferredSessionWork();
  });

  it("keeps the current turn's failure when the conversation is opened again", async () => {
    const user = userEvent.setup();
    const providerFailed = /The model provider could not answer this message/;
    const secondSession = {
      ...existingSession,
      id: "session-2",
      title: "Second session",
      preview: "Second preview",
      last_active: "2026-06-04T12:05:00Z",
    };
    mocks.listHermesSessions.mockResolvedValue([existingSession, secondSession]);
    let firstSessionMessages: unknown[] = [];
    mocks.listHermesSessionMessages.mockImplementation((sessionId: string) =>
      Promise.resolve(sessionId === "session-1" ? firstSessionMessages : []),
    );

    const { rerender } = render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "first question");
    const askedAt = new Date(Date.now() - 1000).toISOString();
    // The agent loop stored one step, then the next model call failed. Hermes
    // stores the step but not the failure.
    firstSessionMessages = [
      { id: "m1", role: "user", content: "first question", timestamp: askedAt },
      { id: "m2", role: "assistant", content: "Let me check.", timestamp: askedAt },
    ];
    emitGatewayEvent({
      type: "error",
      session_id: "runtime-session-1",
      payload: { message: "upstream_provider_failed" },
    });
    expect(await screen.findByText(providerFailed)).toBeInTheDocument();
    await flushDeferredSessionWork();

    rerender(<AgentWorkspace initialSession={secondSession} />);
    await waitFor(() => expect(screen.queryByText(providerFailed)).toBeNull());
    rerender(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Let me check.")).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(screen.getByText(providerFailed)).toBeInTheDocument();
    await flushDeferredSessionWork();
  });

  it("fetches the stored copy of a finished turn a steer clears away", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      mocks.listHermesSessionMessages.mockResolvedValue([]);
      render(<AgentWorkspace initialSession={existingSession} />);
      await sendFirstTurn(user, "run the benchmark");
      const askedAt = new Date(Date.now() - 2000).toISOString();
      // Every post-turn fetch comes back before the reply is stored.
      mocks.listHermesSessionMessages.mockResolvedValue([
        { id: "m1", role: "user", content: "run the benchmark", timestamp: askedAt },
      ]);
      streamReply("Started it in the background.");
      await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
      await act(async () => {
        await vi.advanceTimersByTimeAsync(4000);
      });

      // The gateway chains a turn that opens on a tool call, and the user
      // steers it. By now the store has caught up.
      emitGatewayEvent({
        type: "tool.start",
        session_id: "runtime-session-1",
        payload: { name: "terminal", tool_id: "tool-1" },
      });
      await waitFor(() => expect(screen.getByLabelText("Stop Sub Rosa")).toBeInTheDocument());
      mocks.listHermesSessionMessages.mockResolvedValue([
        { id: "m1", role: "user", content: "run the benchmark", timestamp: askedAt },
        {
          id: "m2",
          role: "assistant",
          content: "Started it in the background.",
          timestamp: askedAt,
        },
      ]);
      // While a turn runs the send button is Stop; Enter steers.
      await user.type(screen.getByRole("textbox"), "also report the memory use");
      await user.keyboard("{Enter}");
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith(
          "session.steer",
          expect.objectContaining({ text: "also report the memory use" }),
        ),
      );

      // The steer drops the finished turn's frames; its stored copy replaces
      // them right away, not at the next working poll.
      await waitFor(
        () =>
          expect(within(timelineOf()).getAllByText("Started it in the background.")).toHaveLength(
            1,
          ),
        { timeout: 1000 },
      );
    } finally {
      vi.useRealTimers();
    }
    await flushDeferredSessionWork();
  }, 15000);

  it("keeps the opening of a reply streamed in more frames than the live buffer holds", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "write a long answer");
    emitGatewayEvent({ type: "message.start", session_id: "runtime-session-1" });
    act(() => {
      for (let index = 0; index < 250; index += 1) {
        for (const handler of mocks.gatewayEventHandlers) {
          handler({
            type: "message.delta",
            session_id: "runtime-session-1",
            payload: { text: `w${index} ` },
          });
        }
      }
    });

    const reply = await screen.findByText(/w249/);
    expect(reply.textContent?.startsWith("w0 w1 w2")).toBe(true);
    await flushDeferredSessionWork();
  });

  // The memoized runtime session id outlives its runtime whenever Hermes
  // restarts between turns. Nothing evicted it, so the gateway kept answering
  // "Session not found" and the conversation was unusable until the app was
  // restarted — the reported failure when picking a session back up.
  it("recovers a send whose memoized runtime died between turns", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    let resumeCount = 0;
    let submitCount = 0;
    mocks.gatewayRequest.mockImplementation((method: string, params: Record<string, unknown>) => {
      if (method === "session.resume") {
        resumeCount += 1;
        return Promise.resolve({ session_id: `runtime-session-${resumeCount}` });
      }
      if (method === "prompt.submit") {
        submitCount += 1;
        // The first send lands on the memoized (now dead) runtime.
        if (params.session_id === "runtime-session-1" && submitCount === 1) {
          return Promise.reject(
            new Error('Hermes API returned 404 Not Found: {"detail":"Session not found"}'),
          );
        }
        return Promise.resolve({});
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    await user.type(await screen.findByRole("textbox"), "s'en est où ?");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    // Resolved onto a fresh runtime and replayed — one send, not a dead end.
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "s'en est où ?",
      }),
    );
    expect(screen.getByText("s'en est où ?")).toBeInTheDocument();
    // No error banner and no lost text: the user never sees the wire 404.
    expect(screen.queryByText(/Session not found/)).toBeNull();
    expect(screen.queryByText(/could not reopen this conversation/i)).toBeNull();
  });

  it("explains a send whose session no runtime can reopen, without notifying", async () => {
    const user = userEvent.setup();
    const statuses: AgentSessionStatusDetail[] = [];
    const onStatus = (event: Event) => {
      statuses.push((event as CustomEvent<AgentSessionStatusDetail>).detail);
    };
    window.addEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    // The runtime resumes, but every prompt bounces off a session it no longer
    // has — so the recovery replay runs and still fails.
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") return Promise.resolve({ session_id: "runtime-session-9" });
      if (method === "prompt.submit") {
        return Promise.reject(
          new Error('Hermes API returned 404 Not Found: {"detail":"Session not found"}'),
        );
      }
      return Promise.resolve({});
    });

    try {
      render(<AgentWorkspace initialSession={existingSession} />);
      await user.type(await screen.findByRole("textbox"), "s'en est où ?");
      await user.click(screen.getByRole("button", { name: "Send message" }));

      expect(await screen.findByText(/could not reopen this conversation/i)).toBeInTheDocument();
      // The raw wire error never reaches the user.
      expect(screen.queryByText(/404 Not Found/)).toBeNull();
      // The status still flows (the menu bar has to leave "working"), but it is
      // marked silent so no desktop notification repeats what the composer just
      // said about a send the user watched fail.
      const failure = statuses.find((detail) => detail.status === "failed");
      expect(failure?.silent).toBe(true);
    } finally {
      window.removeEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
    }
  });

  it("explains a send whose session cannot even be resumed", async () => {
    // The other shape of the same failure: the resume itself 404s, so the send
    // never reaches a runtime. The user gets the same actionable sentence, and
    // the session was never announced as running so nothing has to walk that
    // back.
    const user = userEvent.setup();
    const statuses: AgentSessionStatusDetail[] = [];
    const onStatus = (event: Event) => {
      statuses.push((event as CustomEvent<AgentSessionStatusDetail>).detail);
    };
    window.addEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
    mocks.listHermesSessionMessages.mockResolvedValue([]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.reject(
          new Error('Hermes API returned 404 Not Found: {"detail":"Session not found"}'),
        );
      }
      return Promise.resolve({});
    });

    try {
      render(<AgentWorkspace initialSession={existingSession} />);
      await user.type(await screen.findByRole("textbox"), "s'en est où ?");
      await user.click(screen.getByRole("button", { name: "Send message" }));

      expect(await screen.findByText(/could not reopen this conversation/i)).toBeInTheDocument();
      expect(screen.queryByText(/404 Not Found/)).toBeNull();
      expect(statuses.some((detail) => detail.status === "running")).toBe(false);
      expect(statuses.filter((detail) => detail.status === "failed" && !detail.silent)).toEqual([]);
    } finally {
      window.removeEventListener(AGENT_SESSION_STATUS_EVENT, onStatus);
    }
  });

  // The v1.27.0 shape of long work: park it in a background process, report it,
  // end the turn, and let the gateway chain the next turn when it finishes. The
  // app showed nothing at all in between — a settled turn and an idle composer,
  // which is what "the chat looks dead" was.
  const backgroundLaunchEvent = (command: string, toolCallId = "bg-call-1") => ({
    type: "tool.start",
    session_id: "runtime-session-1",
    payload: {
      tool_call_id: toolCallId,
      name: "terminal",
      arguments: { command, background: true },
    },
  });

  it("keeps saying a background task is running after its turn ended", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    emitGatewayEvent(backgroundLaunchEvent("python run_benchmark.py --all"));
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });

    // The turn is over — and the session still visibly has work in flight.
    await waitFor(() => expect(screen.queryByLabelText("Stop Sub Rosa")).toBeNull());
    expect(screen.getByText("Running in the background")).toBeInTheDocument();
    // The composer's notice names the command (the tool row names it too).
    const notice = screen.getByText("Running in the background").parentElement as HTMLElement;
    expect(within(notice).getByText("python run_benchmark.py --all")).toBeInTheDocument();

    // And the app does not claim the turn died: it is waiting, not interrupted.
    expect(screen.queryByText(INTERRUPTED_NOTICE)).toBeNull();
    await flushDeferredSessionWork();
  });

  it("hands over from the finished process to the turn it chains", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    render(<AgentWorkspace initialSession={existingSession} />);
    await sendFirstTurn(user, "run the benchmark");
    emitGatewayEvent(backgroundLaunchEvent("python run_benchmark.py --all"));
    emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });
    expect(screen.getByText("Running in the background")).toBeInTheDocument();

    emitGatewayEvent({
      type: "background.complete",
      session_id: "runtime-session-1",
      payload: { handle: "bg-call-1" },
    });
    // The gap between the process ending and the chained turn speaking is where
    // the user is most likely to think the agent gave up.
    expect(
      screen.getByText("Background task finished. Sub Rosa is picking it back up."),
    ).toBeInTheDocument();

    emitGatewayEvent({
      type: "message.start",
      session_id: "runtime-session-1",
    });
    await waitFor(() => expect(screen.queryByText(/picking it back up/)).toBeNull());
    await flushDeferredSessionWork();
  });

  it("tells the sidebar which sessions have a job running in the background", async () => {
    // The chat banner only covers the conversation in front of the user; a
    // parked task on any other session would otherwise be invisible.
    const user = userEvent.setup();
    const broadcasts: AgentSessionsChangedDetail[] = [];
    const onSessions = (event: Event) => {
      broadcasts.push((event as CustomEvent<AgentSessionsChangedDetail>).detail);
    };
    window.addEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessions);
    mocks.listHermesSessionMessages.mockResolvedValue([]);

    try {
      render(<AgentWorkspace initialSession={existingSession} />);
      await sendFirstTurn(user, "run the benchmark");
      emitGatewayEvent(backgroundLaunchEvent("python run_benchmark.py --all"));
      emitGatewayEvent({ type: "turn.completed", session_id: "runtime-session-1" });

      await waitFor(() => expect(broadcasts.at(-1)?.backgroundSessionIds).toContain("session-1"));
      // It is not "working" — the turn is over. Two different states, and the
      // sidebar shows them differently.
      expect(broadcasts.at(-1)?.workingSessionIds).not.toContain("session-1");

      emitGatewayEvent({
        type: "background.complete",
        session_id: "runtime-session-1",
        payload: { handle: "bg-call-1" },
      });
      await waitFor(() => expect(broadcasts.at(-1)?.backgroundSessionIds).toEqual([]));
      await flushDeferredSessionWork();
    } finally {
      window.removeEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessions);
    }
  });

  it("keeps polling when a follow-up user message is still only pending locally", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "previous request",
        timestamp: "2026-06-04T12:00:00.000Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "previous answer",
        timestamp: "2026-06-04T12:00:01.000Z",
      },
    ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });
    let resolveEnsureSession: (value: unknown) => void = () => {};
    mocks.ensureHermesBridgeSession.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveEnsureSession = resolve;
        }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText("previous answer")).toBeInTheDocument();
    const initialSessionListCalls = mocks.listHermesSessions.mock.calls.length;

    await user.type(screen.getByRole("textbox"), "follow up while pending");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.ensureHermesBridgeSession).toHaveBeenCalledWith(
        expect.objectContaining({
          sessionId: "session-1",
        }),
      ),
    );

    vi.useFakeTimers();
    try {
      await act(async () => {
        resolveEnsureSession({});
        await Promise.resolve();
        await Promise.resolve();
      });

      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "follow up while pending",
      });
      expect(screen.getByText("Thinking…")).toBeInTheDocument();
      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(initialSessionListCalls + 1);
      const sessionListCallsAfterSubmit = mocks.listHermesSessions.mock.calls.length;

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });

      expect(screen.getByText("follow up while pending")).toBeInTheDocument();
      expect(screen.getByText("Thinking…")).toBeInTheDocument();
      expect(mocks.listHermesSessions).toHaveBeenCalledTimes(sessionListCallsAfterSubmit + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("submits leading skill slash commands as explicit skill context", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: true,
      },
      {
        name: "os-platform",
        description: "Read live Open Software Issues",
        enabled: true,
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(
      screen.getByRole("textbox"),
      "/repo-build-pr /os-platform implement issue JUN-46",
    );
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("repo-build-pr"));
    expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("os-platform");

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({
          session_id: "runtime-session-1",
          text: expect.stringContaining("---EXPLICIT SKILLS---"),
        }),
      ),
    );
    const submitCall = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    );
    const submittedText = submitCall?.[1]?.text as string;
    expect(submittedText).toContain("Skill: repo-build-pr");
    expect(submittedText).toContain("Skill: os-platform");
    expect(submittedText).toContain("implement issue JUN-46");
    expect(submittedText).not.toContain("/repo-build-pr /os-platform implement issue JUN-46");
    expect(screen.getByText("implement issue JUN-46")).toBeInTheDocument();
    expect(screen.queryByText("---EXPLICIT SKILLS---")).toBeNull();
  });

  it("fetches qualified skill documents by backend skill id", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "tools/gh-address-comments",
        description: "Address GitHub review comments",
        enabled: true,
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "/tools/gh-address-comments review PR feedback");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("gh-address-comments"),
    );
    const submitCall = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    );
    const submittedText = submitCall?.[1]?.text as string;
    expect(submittedText).toContain("Skill: tools/gh-address-comments");
    expect(submittedText).toContain("review PR feedback");
  });

  it("sends path-prefixed prompts normally when no skill matches", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: true,
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(
      screen.getByRole("textbox"),
      "/Users/alex/Desktop/report.pdf summarize this file",
    );
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({
          text: "/Users/alex/Desktop/report.pdf summarize this file",
        }),
      ),
    );
    expect(mocks.getHermesBridgeSkill).not.toHaveBeenCalled();
  });

  it("keeps edits made while skill preparation is in flight", async () => {
    const user = userEvent.setup();
    let resolveSkillDocument: (document: {
      name: string;
      relativePath: string;
      content: string;
    }) => void = () => {};
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: true,
      },
    ]);
    mocks.getHermesBridgeSkill.mockReturnValueOnce(
      new Promise((resolve) => {
        resolveSkillDocument = resolve;
      }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    const textbox = screen.getByRole("textbox");
    await user.type(textbox, "/repo-build-pr implement issue JUN-46");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("repo-build-pr"));

    await user.click(textbox);
    // jsdom cannot place a caret from click coordinates. Explicitly append the
    // edit so this assertion tests draft preservation, not click positioning.
    const range = document.createRange();
    range.selectNodeContents(textbox);
    range.collapse(false);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    fireEvent(document, new Event("selectionchange"));
    await user.type(textbox, " and keep this draft edit", { skipClick: true });
    resolveSkillDocument({
      name: "repo-build-pr",
      relativePath: "repo-build-pr/SKILL.md",
      content: "# Repo build PR\n\nOpen a draft PR.",
    });

    await waitFor(() =>
      expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
        true,
      ),
    );
    // The editor applies the kept draft in its own transaction; under load
    // (coverage instrumentation, a full suite) it can land a tick after the
    // submit is observed, so wait for it rather than read it synchronously.
    await waitFor(() =>
      expect(textbox).toHaveTextContent(
        "/repo-build-pr implement issue JUN-46 and keep this draft edit",
      ),
    );
  });

  it("keeps the draft and suggests matches for an unknown skill command", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: true,
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "/repo-build implement issue JUN-46");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(
      await screen.findByText("Could not find skill /repo-build. Try /repo-build-pr."),
    ).toBeInTheDocument();
    expect(screen.getByRole("textbox")).toHaveTextContent("/repo-build implement issue JUN-46");
    expect(mocks.getHermesBridgeSkill).not.toHaveBeenCalled();
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
  });

  it("rejects disabled skill slash commands", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: false,
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "/repo-build-pr implement issue JUN-46");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(
      await screen.findByText("/repo-build-pr is disabled. Enable it in Agent settings to use it."),
    ).toBeInTheDocument();
    expect(screen.getByRole("textbox")).toHaveTextContent("/repo-build-pr implement issue JUN-46");
    expect(mocks.getHermesBridgeSkill).not.toHaveBeenCalled();
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
  });

  it("retries skill loading on submit after a silent slash-prefetch failure", async () => {
    const user = userEvent.setup();
    mocks.hermesBridgeSkills
      .mockRejectedValueOnce(new Error("Hermes bridge is starting."))
      .mockResolvedValue([
        {
          name: "repo-build-pr",
          description: "Build a branch and open a PR",
          enabled: true,
        },
      ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "/");
    await waitFor(() => expect(mocks.hermesBridgeSkills).toHaveBeenCalled());

    await user.type(screen.getByRole("textbox"), "repo-build-pr implement issue JUN-46");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() => expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("repo-build-pr"));
    expect(
      mocks.gatewayRequest.mock.calls.some(
        ([method, params]) =>
          method === "prompt.submit" &&
          typeof params?.text === "string" &&
          params.text.includes("implement issue JUN-46"),
      ),
    ).toBe(true);
  });

  it("shares an in-flight slash-prefetch with submit", async () => {
    const user = userEvent.setup();
    let resolveSkills: (
      skills: Array<{
        name: string;
        description: string;
        enabled: boolean;
      }>,
    ) => void = () => {};
    mocks.hermesBridgeSkills.mockReturnValueOnce(
      new Promise((resolve) => {
        resolveSkills = resolve;
      }),
    );

    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "/");
    await waitFor(() => expect(mocks.hermesBridgeSkills).toHaveBeenCalledTimes(1));

    await user.type(screen.getByRole("textbox"), "repo-build-pr implement issue JUN-46");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    expect(mocks.hermesBridgeSkills).toHaveBeenCalledTimes(1);

    resolveSkills([
      {
        name: "repo-build-pr",
        description: "Build a branch and open a PR",
        enabled: true,
      },
    ]);

    await waitFor(() => expect(mocks.getHermesBridgeSkill).toHaveBeenCalledWith("repo-build-pr"));
    expect(mocks.hermesBridgeSkills).toHaveBeenCalledTimes(1);
  });

  it("renders generated workspace files mentioned by Hermes as downloadable artifacts", async () => {
    const user = userEvent.setup();
    const samplePath =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/sample.pdf";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "sample.pdf",
              path: samplePath,
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Done. The PDF is available as `sample.pdf`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByLabelText("Generated files")).toBeInTheDocument();
    expect(screen.getAllByText("sample.pdf").length).toBeGreaterThan(0);

    await user.click(screen.getByRole("button", { name: "Download sample.pdf" }));

    // Rust opens the save dialog, so the command receives the source path and a
    // suggested name — never a destination the webview chose.
    await waitFor(() => {
      expect(mocks.saveHermesBridgeFile).toHaveBeenCalledWith(samplePath, "sample.pdf");
    });
  });

  it("renders a workspace file's download card only on the first response that mentions it", async () => {
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "report.md",
              path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/report.md",
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Done — I saved the summary as `report.md`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
      {
        id: "message-2",
        role: "user",
        content: "Add a conclusion section.",
        timestamp: "2026-06-04T18:40:00Z",
      },
      {
        id: "message-3",
        role: "assistant",
        content: "I added a conclusion to report.md.",
        timestamp: "2026-06-04T18:41:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByLabelText("Generated files")).toBeInTheDocument();
    expect(screen.getAllByLabelText("Generated files")).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: "Download report.md" })).toHaveLength(1);
  });

  it("opens a markdown artifact in the viewer panel with rendered content", async () => {
    const user = userEvent.setup();
    const reportPath =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/report.md";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "report.md",
              path: reportPath,
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Done — I saved the summary as `report.md`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);
    mocks.hermesBridgeFileText.mockResolvedValue("# Quarterly summary\n\nRevenue grew.");

    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "Open report.md" }));

    const panel = await screen.findByRole("complementary", { name: "Files" });
    expect(mocks.hermesBridgeFileText).toHaveBeenCalledWith(reportPath);
    expect(
      await within(panel).findByRole("heading", { name: "Quarterly summary" }),
    ).toBeInTheDocument();
    expect(within(panel).getByText("Revenue grew.")).toBeInTheDocument();

    // Find-in-file highlights matches inside the rendered document.
    await user.click(within(panel).getByRole("button", { name: "Find in file" }));
    await user.type(within(panel).getByLabelText("Find in file"), "revenue");
    // Highlighting trails typing by a short debounce.
    await waitFor(() => expect(panel.querySelectorAll("mark").length).toBeGreaterThan(0));
    expect(panel.querySelectorAll("mark")[0]).toHaveTextContent(/revenue/i);
    await user.keyboard("{Escape}"); // clear
    await user.keyboard("{Escape}"); // collapse
    expect(panel.querySelectorAll("mark")).toHaveLength(0);

    // The source toggle swaps the rendered document for the raw markdown.
    await user.click(within(panel).getByRole("button", { name: "Source" }));
    expect(within(panel).getByText(/# Quarterly summary/)).toBeInTheDocument();

    await user.click(within(panel).getByRole("button", { name: "Close files" }));
    expect(screen.queryByRole("complementary", { name: "Files" })).not.toBeInTheDocument();
  });

  // SKIPPED while the Agent activity drawer's entry point is hidden
  // (ACTIVITY_DRAWER_ENABLED=false in AgentWorkspace, parking the open-wrong-
  // session bug). These two reach feature 14's artifacts timeline THROUGH the
  // drawer toggle, which no longer renders. The artifacts section itself stays
  // covered by agent-artifacts-section.test.tsx; un-skip when the flag flips back.
  it.skip("shows a tool-touched file in the activity drawer's artifacts timeline and opens it in the preview flow", async () => {
    const user = userEvent.setup();
    const reportPath =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/timeline.md";
    mocks.hermesBridgeFileText.mockResolvedValue("# Timeline\n\nBody.");

    render(<AgentWorkspace />);
    // Wait for the workspace (and the auto-selected existing session) to settle.
    await screen.findByRole("button", { name: "Show agent activity" });

    // Feed the SAME singleton store the live classify site feeds: a
    // tool.complete that wrote a file under the selected session (session-1).
    act(() => {
      const event = classifyHermesEvent({
        type: "tool.complete",
        session_id: "session-1",
        payload: { name: "write_file", path: reportPath },
      });
      hermesArtifactStore.record(event, "sandboxed");
    });

    // Open the activity drawer; its Artifacts section lists the file.
    await user.click(screen.getByRole("button", { name: "Show agent activity" }));
    const artifacts = await screen.findByRole("region", { name: "Artifacts" });
    expect(within(artifacts).getByText("timeline.md")).toBeInTheDocument();
    // Sandboxed session => the path-safety label reads "sandboxed".
    expect(within(artifacts).getByText(/sandbox/i)).toBeInTheDocument();

    // Clicking the artifact routes into the EXISTING preview flow, which
    // fetches the file text via the bridge command.
    await user.click(within(artifacts).getByRole("button", { name: /timeline\.md/i }));
    await waitFor(() => expect(mocks.hermesBridgeFileText).toHaveBeenCalledWith(reportPath));
  });

  // SKIPPED: see the note above. Reaches the artifacts timeline through the
  // hidden activity drawer toggle; un-skip when ACTIVITY_DRAWER_ENABLED is true.
  it.skip("marks a failed file access as failed in the artifacts timeline", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    await screen.findByRole("button", { name: "Show agent activity" });

    act(() => {
      const event = classifyHermesEvent({
        type: "tool.complete",
        session_id: "session-1",
        payload: {
          name: "read_file",
          path: "/root/secret.txt",
          error: "permission denied",
        },
      });
      hermesArtifactStore.record(event, "unrestricted");
    });

    await user.click(screen.getByRole("button", { name: "Show agent activity" }));
    const artifacts = await screen.findByRole("region", { name: "Artifacts" });
    const row = within(artifacts).getByRole("listitem");
    expect(row).toHaveAttribute("data-action", "failed");
    expect(within(row).getByText(/failed/i)).toBeInTheDocument();
    // An unrestricted session's real path is labeled as such.
    expect(within(row).getByText(/unrestricted/i)).toBeInTheDocument();
  });

  it("lists every surfaced file behind the session bar files button", async () => {
    const user = userEvent.setup();
    const workspaceRoot =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: workspaceRoot,
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "report.md",
              path: `${workspaceRoot}/report.md`,
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
            {
              name: "notes.txt",
              path: `${workspaceRoot}/notes.txt`,
              kind: "file",
              size: 420,
              modifiedAt: "2026-06-04T18:40:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Saved `report.md` and `notes.txt`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);
    mocks.hermesBridgeFileText.mockResolvedValue("plain text body");

    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "View files (2)" }));

    const panel = await screen.findByRole("complementary", { name: "Files" });
    expect(within(panel).getByText("report.md")).toBeInTheDocument();

    // Opening a non-markdown file from the list shows its raw text.
    await user.click(within(panel).getByText("notes.txt"));
    expect(await within(panel).findByText("plain text body")).toBeInTheDocument();
    expect(mocks.hermesBridgeFileText).toHaveBeenCalledWith(`${workspaceRoot}/notes.txt`);

    // Back returns to the list of every surfaced file.
    await user.click(within(panel).getByRole("button", { name: "All files" }));
    expect(within(panel).getByText("report.md")).toBeInTheDocument();

    // The header magnifier expands into the filter; typing narrows the list.
    await user.click(within(panel).getByRole("button", { name: "Filter files" }));
    const filter = within(panel).getByLabelText("Filter files");
    await user.type(filter, "notes");
    expect(within(panel).queryByText("report.md")).not.toBeInTheDocument();
    expect(within(panel).getByText("notes.txt")).toBeInTheDocument();

    // Esc walks back one step at a time: clear, collapse, close.
    await user.keyboard("{Escape}");
    expect(within(panel).getByText("report.md")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(within(panel).queryByRole("searchbox")).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("complementary", { name: "Files" })).not.toBeInTheDocument();
  });

  it("opens my assistants in the right-hand panel, from a new session too", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    const toggle = await screen.findByRole("button", { name: "My assistants" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    await user.click(toggle);

    const panel = await screen.findByRole("complementary", { name: "My assistants" });
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(within(panel).getByRole("tab", { name: "Assistants" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(within(panel).getByText("Assistant library home")).toBeVisible();

    // Your devices is the second tab; the library stays mounted behind it.
    await user.click(within(panel).getByRole("tab", { name: "Your devices" }));
    expect(within(panel).getByText("Synced conversations")).toBeVisible();
    expect(within(panel).getByText("Assistant library home")).not.toBeVisible();

    // Not modal: Escape closes it, as does the toggle.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("complementary", { name: "My assistants" })).not.toBeInTheDocument();
    await user.click(toggle);
    expect(await screen.findByRole("complementary", { name: "My assistants" })).toBeInTheDocument();
    await user.click(toggle);
    expect(screen.queryByRole("complementary", { name: "My assistants" })).not.toBeInTheDocument();
  });

  it("lands an assistant conversation link in the panel while the chat is shown", async () => {
    render(<AgentWorkspace />);
    await screen.findByRole("button", { name: "My assistants" });

    act(() => openAssistants("assistant-task"));

    const panel = await screen.findByRole("complementary", { name: "My assistants" });
    expect(within(panel).getByText("Assistant library assistant-task")).toBeInTheDocument();
  });

  it("shares one right-hand slot between the files and the assistants", async () => {
    const user = userEvent.setup();
    const workspaceRoot =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: workspaceRoot,
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "report.md",
              path: `${workspaceRoot}/report.md`,
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Saved `report.md`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "View files (1)" }));
    expect(await screen.findByRole("complementary", { name: "Files" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "My assistants" }));
    expect(await screen.findByRole("complementary", { name: "My assistants" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Files" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "View files (1)" }));
    expect(await screen.findByRole("complementary", { name: "Files" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "My assistants" })).not.toBeInTheDocument();
  });

  it("does not surface files only mentioned inside tool output", async () => {
    const user = userEvent.setup();
    const workspaceRoot =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: workspaceRoot,
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "sample.pdf",
              path: `${workspaceRoot}/sample.pdf`,
              kind: "file",
              size: 1768,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
            {
              name: "screenshot.png",
              path: `${workspaceRoot}/screenshot.png`,
              kind: "file",
              size: 2048,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
            {
              name: "generate_pdf.py",
              path: `${workspaceRoot}/generate_pdf.py`,
              kind: "file",
              size: 512,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "Done. The PDF is available as `sample.pdf`.",
        timestamp: "2026-06-04T18:39:00Z",
        tool_calls: JSON.stringify([
          {
            id: "call-1",
            function: {
              name: "list_files",
              arguments: "{}",
            },
          },
        ]),
      },
      {
        id: "tool-1",
        role: "tool",
        content: "sample.pdf\nscreenshot.png\ngenerate_pdf.py",
        timestamp: "2026-06-04T18:39:01Z",
        tool_call_id: "call-1",
        tool_name: "list_files",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByLabelText("Generated files")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Download sample.pdf" })).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Download screenshot.png" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Download generate_pdf.py" }),
    ).not.toBeInTheDocument();

    await user.click(await screen.findByRole("button", { name: "View files (1)" }));

    const panel = await screen.findByRole("complementary", { name: "Files" });
    expect(within(panel).getByText("sample.pdf")).toBeInTheDocument();
    expect(within(panel).queryByText("screenshot.png")).not.toBeInTheDocument();
    expect(within(panel).queryByText("generate_pdf.py")).not.toBeInTheDocument();
  });

  it("does not render download cards for files the user attached", async () => {
    const attachedPath =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/june-context.md";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "june-context.md",
              path: attachedPath,
              kind: "file",
              size: 14336,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "user",
        content: [
          "Summarize this.",
          "",
          "Attached files copied into the June workspace:",
          "- june-context.md (Workspace): june-context.md",
          "",
          "Use these file paths when inspecting or operating on the files.",
        ].join("\n"),
        timestamp: "2026-06-04T18:38:00Z",
      },
      {
        id: "message-2",
        role: "assistant",
        content: "Here's a summary of june-context.md: it covers the plan.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText(/Here's a summary/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Generated files")).not.toBeInTheDocument();
  });

  it("renders one download card when two workspace copies share a file name", async () => {
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "notes.md",
              path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/notes.md",
              kind: "file",
              size: 512,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
            {
              name: "archive",
              path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/archive",
              kind: "directory",
              children: [
                {
                  name: "notes.md",
                  path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/archive/notes.md",
                  kind: "file",
                  size: 512,
                  modifiedAt: "2026-06-04T18:39:00Z",
                },
              ],
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "I wrote everything up in notes.md.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByLabelText("Generated files")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Download notes.md" })).toHaveLength(1);
  });

  it("renders generated workspace images as file cards without previews", async () => {
    const screenshotPath =
      "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/screenshot.png";
    mocks.hermesBridgeFilesystemSnapshot.mockResolvedValue({
      roots: [
        {
          id: "workspace",
          label: "Workspace",
          path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace",
          description: "Hermes scratch files and generated outputs.",
          entries: [
            {
              name: "screenshot.png",
              path: screenshotPath,
              kind: "file",
              size: 2048,
              modifiedAt: "2026-06-04T18:39:00Z",
            },
          ],
        },
      ],
    });
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "message-1",
        role: "assistant",
        content: "I saved the screenshot as `screenshot.png`.",
        timestamp: "2026-06-04T18:39:00Z",
      },
    ]);

    render(<AgentWorkspace />);

    // Images get the same icon · name · size card as every other file type —
    // no thumbnail, so no preview round-trip to the bridge.
    expect(
      await screen.findByRole("button", { name: "Download screenshot.png" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("img", { name: "screenshot.png" })).not.toBeInTheDocument();
    expect(mocks.hermesBridgeFilePreview).not.toHaveBeenCalledWith(screenshotPath);
  });

  it("imports dropped files into the Hermes workspace before submitting", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    expect(document.querySelector(".agent-attachment-chip img")).toHaveAttribute(
      "src",
      "data:image/png;base64,preview",
    );
    await user.type(screen.getByRole("textbox"), "what is in this image?");
    const sendButton = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(sendButton).not.toBeDisabled());
    await user.click(sendButton);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: expect.stringContaining("uploads/screenshot.png"),
      }),
    );
    const submitted = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    )?.[1] as { text: string };
    expect(submitted.text).toContain(`Attached files copied into the ${PRODUCT_NAME} workspace:`);
    expect(submitted.text).toContain(
      "Use these file paths when inspecting or operating on the files.",
    );
    expect(submitted.text).not.toContain("co.opensoftware.june");
    expect(submitted.text).not.toContain("June Hermes");
    expect(mocks.importHermesBridgeFile).toHaveBeenCalledWith(
      "/Users/alex/Library/Application Support/CleanShot/media/screenshot.png",
    );
  });

  it("imports typed file paths from the /file slash command", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    const composer = screen.getByRole("textbox");
    await user.type(composer, '/file "/Users/alex/Desktop/Q2 report.pdf"');
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.importHermesBridgeFile).toHaveBeenCalledWith(
        "/Users/alex/Desktop/Q2 report.pdf",
      ),
    );
    expect(await screen.findByText("Q2 report.pdf")).toBeInTheDocument();
    expect(composer.textContent).toBe("");
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
  });

  it("uses a text fallback when the selected model cannot read image attachments", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "what is in this image?");
    const sendButton = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(sendButton).not.toBeDisabled());
    await user.click(sendButton);

    await waitFor(() =>
      expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
        true,
      ),
    );
    expect(
      mocks.gatewayRequest.mock.calls.some(([method]) => method === "image.attach_bytes"),
    ).toBe(false);

    const submitted = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    )?.[1] as { text: string };
    expect(submitted.text).toContain(`Attached files copied into the ${PRODUCT_NAME} workspace:`);
    expect(submitted.text).toContain("--- Attached Context ---");
    expect(submitted.text).toContain(`GLM 5.2 does not support image input in ${PRODUCT_NAME}.`);
    expect(submitted.text).toContain("Do not call vision_analyze");
    expect(submitted.text).toContain(
      "ask the user to describe the image or paste the relevant text",
    );
  });

  it("warns and offers a one-tap switch when an image is attached to a non-vision model", async () => {
    // Hero mode (no open session) so the switch writes the global text-model
    // default through setVeniceModel rather than a per-chat gateway dispatch.
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    mocks.listHermesSessions.mockResolvedValue([]);
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: [
        {
          provider: "venice",
          id: "zai-org-glm-5-2",
          name: "GLM 5.2",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "qwen-vl",
          name: "Qwen VL",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling", "supportsVision"],
        },
      ],
    });
    mocks.setVeniceModel.mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    expect(await screen.findByText("GLM 5.2 can't read images.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Switch to Qwen VL" }));

    await waitFor(() => expect(mocks.setVeniceModel).toHaveBeenCalledWith("generation", "qwen-vl"));
    // The switch picks the image-capable model and keeps the dropped image.
    expect(screen.getByText("screenshot.png")).toBeInTheDocument();
  });

  it("warns before sending composer text that exceeds the active model context", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "short-context",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "short-context",
      models: [
        {
          provider: "venice",
          id: "short-context",
          name: "Short context",
          modelType: "text",
          privacy: "private",
          contextTokens: 16,
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "long-context",
          name: "Long context",
          modelType: "text",
          privacy: "private",
          contextTokens: 256,
          traits: [],
          capabilities: ["functionCalling"],
        },
      ],
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    await screen.findByRole("button", { name: "Model: Short context" });
    await user.type(screen.getByRole("textbox"), "a".repeat(100));
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(await screen.findByText(/This message is about/)).toHaveTextContent(
      "over Short context's 16 token context window.",
    );
    expect(screen.getByRole("button", { name: "Proceed" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit message" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Switch to Long context" })).toBeInTheDocument();
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );

    await user.click(screen.getByRole("button", { name: "Proceed" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
        true,
      ),
    );
  });

  it("switches to a larger-context model from the oversize composer warning", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "short-context",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "short-context",
      models: [
        {
          provider: "venice",
          id: "short-context",
          name: "Short context",
          modelType: "text",
          privacy: "private",
          contextTokens: 16,
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "long-context",
          name: "Long context",
          modelType: "text",
          privacy: "private",
          contextTokens: 256,
          traits: [],
          capabilities: ["functionCalling"],
        },
      ],
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    await screen.findByRole("button", { name: "Model: Short context" });
    await user.type(screen.getByRole("textbox"), "a".repeat(100));
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await user.click(await screen.findByRole("button", { name: "Switch to Long context" }));

    expect(await screen.findByRole("button", { name: "Model: Long context" })).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.queryByText(/This message is about/)).not.toBeInTheDocument(),
    );

    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
        true,
      ),
    );
  });

  it("estimates skill-expanded composer prompts before sending", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "short-context",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "short-context",
      models: [
        {
          provider: "venice",
          id: "short-context",
          name: "Short context",
          modelType: "text",
          privacy: "private",
          contextTokens: 64,
          traits: [],
          capabilities: ["functionCalling"],
        },
      ],
    });
    mocks.hermesBridgeSkills.mockResolvedValue([
      {
        name: "large-skill",
        description: "Adds a large instruction block.",
        category: "Testing",
        enabled: true,
      },
    ]);
    mocks.getHermesBridgeSkill.mockResolvedValue({
      name: "large-skill",
      relativePath: "large-skill/SKILL.md",
      content: `# Large skill\n\n${"Follow this instruction. ".repeat(80)}`,
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);

    await screen.findByRole("button", { name: "Model: Short context" });
    await user.type(screen.getByRole("textbox"), "/large-skill summarize");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(await screen.findByText(/This message is about/)).toHaveTextContent(
      "over Short context's 64 token context window.",
    );
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
  });

  it("counts pending attachment size in the oversize composer estimate", async () => {
    mocks.providerModelSettings.mockResolvedValue({
      settings: {
        transcriptionProvider: "venice",
        transcriptionModel: "nvidia/parakeet-tdt-0.6b-v3",
        generationModel: "short-context",
      },
    });
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "short-context",
      models: [
        {
          provider: "venice",
          id: "short-context",
          name: "Short context",
          modelType: "text",
          privacy: "private",
          contextTokens: 100,
          traits: [],
          capabilities: ["functionCalling"],
        },
      ],
    });
    const user = userEvent.setup();

    render(<AgentWorkspace initialSession={existingSession} />);
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Desktop/large-notes.txt"],
      },
    });

    expect(await screen.findByText("large-notes.txt")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(await screen.findByText(/This message is about/)).toHaveTextContent(
      "over Short context's 100 token context window.",
    );
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
  });

  it("prefers the suggested vision model over the first eligible one (JUN-165)", async () => {
    // The banner action is a one-tap fix, and with several image-capable models
    // it prefers a curated suggested pick (Kimi K2.6) rather than the
    // alphabetically-first vision model — otherwise it lands on an arbitrary
    // model like Claude Fable 5. Qwen VL is listed first here to prove the
    // preference overrides list order; no non-vision-scoped picker is opened.
    mocks.listAgentTasks.mockResolvedValue({ items: [] });
    mocks.listHermesSessions.mockResolvedValue([]);
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: [
        {
          provider: "venice",
          id: "zai-org-glm-5-2",
          name: "GLM 5.2",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "qwen-vl",
          name: "Qwen VL",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling", "supportsVision"],
        },
        {
          provider: "venice",
          id: "kimi-k2-6",
          name: "Kimi K2.6",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling", "supportsVision"],
        },
      ],
    });
    mocks.setVeniceModel.mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );
    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });
    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Switch to Kimi K2.6" }));
    // Lands on the suggested vision model (Kimi), not first-listed Qwen VL, and
    // no picker dialog opens.
    await waitFor(() =>
      expect(mocks.setVeniceModel).toHaveBeenCalledWith("generation", "kimi-k2-6"),
    );
    expect(screen.queryByRole("dialog", { name: "Choose text model" })).not.toBeInTheDocument();
  });

  it("attaches the image when the active model id is unresolved", async () => {
    // Regression: a stale or not-yet-loaded model id must not be assumed
    // non-vision. The image still attaches via image.attach_bytes rather than
    // silently downgrading to the text-only fallback.
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "model-not-in-catalog",
      models: [
        {
          provider: "venice",
          id: "kimi-k2-6",
          name: "Kimi K2.6",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
      ],
    });
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "what is in this image?");
    const sendButton = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(sendButton).not.toBeDisabled());
    await user.click(sendButton);

    await waitFor(() =>
      expect(
        mocks.gatewayRequest.mock.calls.some(([method]) => method === "image.attach_bytes"),
      ).toBe(true),
    );
    const submitted = mocks.gatewayRequest.mock.calls.find(
      ([method]) => method === "prompt.submit",
    )?.[1] as { text: string };
    expect(submitted.text).not.toContain("does not support image input");
  });

  it("shows no image-input warning when the selected model reads images", async () => {
    mockGlmCapabilities(["functionCalling", "supportsVision"]);
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Switch to / })).not.toBeInTheDocument();
  });

  it("attaches a dropped image to the session via image.attach_bytes and marks it attached", async () => {
    // Feature 19: on submit, an imported image is sent to the session through
    // the structured image.attach_bytes RPC, the chip flips to "Attached", and the
    // attachment lands in the artifact timeline — without the base64 ever
    // reaching the sanitized trace export.
    mockGlmCapabilities(["functionCalling", "supportsVision"]);
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "what is in this image?");
    const sendButton = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(sendButton).not.toBeDisabled());
    await user.click(sendButton);

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("image.attach_bytes", {
        session_id: "runtime-session-1",
        mime_type: "image/png",
        content_base64: "cHJldmlldw==",
        filename: "screenshot.png",
      }),
    );
    // The bytes come from the sizing command, with this turn's budget — not
    // from the byte-faithful preview. A 2.4 MB screenshot read raw here is what
    // made every size gate downstream reject the turn as "prompt too long".
    expect(mocks.hermesBridgeImageForModel).toHaveBeenCalledWith(
      expect.stringContaining("screenshot.png"),
      expect.any(Number),
    );

    // image.attach_bytes precedes prompt.submit for the same turn.
    const attachIndex = mocks.gatewayRequest.mock.calls.findIndex(
      ([method]) => method === "image.attach_bytes",
    );
    const submitIndex = mocks.gatewayRequest.mock.calls.findIndex(
      ([method]) => method === "prompt.submit",
    );
    expect(attachIndex).toBeGreaterThanOrEqual(0);
    expect(submitIndex).toBeGreaterThan(attachIndex);

    // The artifact timeline gets an "attached" image, keyed to the session.
    await waitFor(() => {
      const records = hermesArtifactStore.getRecordsForSession("session-1");
      expect(
        records.some((record) => record.action === "attached" && record.kind === "image"),
      ).toBe(true);
    });

    // The sanitized trace export records the attach but NEVER the base64.
    const trace = JSON.stringify(hermesTraceBuffer.exportSanitizedTrace("session-1"));
    expect(trace).toContain("image.attach_bytes");
    expect(trace).not.toContain("cHJldmlldw==");
    expect(trace).not.toContain("content_base64");
  });

  it("blocks the prompt and warns when an image attach fails", async () => {
    // A failed image.attach_bytes must not silently send the prompt with a missing
    // image: the send is blocked, the chip surfaces the failure, and the
    // composer text is restored for a retry.
    mockGlmCapabilities(["functionCalling", "supportsVision"]);
    const user = userEvent.setup();
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return Promise.resolve({
          session_id: "runtime-session-2",
          stored_session_id: "session-2",
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (method === "image.attach_bytes") {
        return Promise.reject(new Error("attach exploded"));
      }
      return Promise.resolve({});
    });
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.listen).toHaveBeenCalledWith("tauri://drag-drop", expect.any(Function)),
    );

    mocks.eventHandlers.get("tauri://drag-drop")?.({
      payload: {
        paths: ["/Users/alex/Library/Application Support/CleanShot/media/screenshot.png"],
      },
    });

    expect(await screen.findByText("screenshot.png")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "edit this image");
    const sendButton = screen.getByRole("button", { name: "Send message" });
    await waitFor(() => expect(sendButton).not.toBeDisabled());
    await user.click(sendButton);

    // The attach was attempted and rejected; prompt.submit must NOT have run.
    await waitFor(() =>
      expect(
        mocks.gatewayRequest.mock.calls.some(([method]) => method === "image.attach_bytes"),
      ).toBe(true),
    );
    expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
      false,
    );
    // The chip is restored with the failure visible.
    expect(await screen.findByText("Couldn't attach")).toBeInTheDocument();
  });

  it("imports DOM-dropped files by uploading their bytes", async () => {
    // WKWebView never exposes filesystem paths on dropped Files, and Tauri's
    // drag-drop interception is disabled — DOM drops must go through the
    // bytes-based import.
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.drop(form as HTMLFormElement, {
      dataTransfer: {
        files: [new File(["hello"], "notes.txt", { type: "text/plain" })],
      },
    });

    expect(await screen.findByText("notes.txt")).toBeInTheDocument();
    expect(mocks.importHermesBridgeFileBytes).toHaveBeenCalledWith(
      "notes.txt",
      expect.any(Uint8Array),
    );
    expect(mocks.importHermesBridgeFile).not.toHaveBeenCalled();
  });

  it("imports pasted images by uploading clipboard bytes", async () => {
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    mocks.importHermesBridgeFileBytes.mockResolvedValueOnce({
      name: "pasted-image.png",
      path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/pasted-image.png",
      rootLabel: "Workspace",
      size: 5,
      previewDataUrl: "data:image/png;base64,preview",
    });

    const image = new File(["image"], "", { type: "image/png" });
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.paste(form as HTMLFormElement, {
      clipboardData: {
        items: [
          {
            kind: "file",
            type: "image/png",
            getAsFile: () => image,
          },
        ],
        files: [],
      },
    });

    expect(await screen.findByText("pasted-image.png")).toBeInTheDocument();
    expect(document.querySelector(".agent-attachment-chip img")).toHaveAttribute(
      "src",
      "data:image/png;base64,preview",
    );
    expect(mocks.importHermesBridgeFileBytes).toHaveBeenCalledWith(
      "pasted-image.png",
      expect.any(Uint8Array),
    );
    expect(mocks.importHermesBridgeFile).not.toHaveBeenCalled();
  });

  it("puts a new request to the council instead of doing nothing", async () => {
    mocks.councilPlan.mockResolvedValue({
      councilId: "c1",
      seats: [
        {
          id: "shape",
          name: "Shape",
          role: "position",
          charge: "What is actually being asked for.",
          model: "glm",
          modelFamily: "glm",
        },
      ],
      minModelCalls: 5,
      maxModelCalls: 9,
      reusedFamilies: [],
      reusedByChoice: false,
      calls: [
        {
          phase: "blind",
          seatId: "shape",
          model: "glm",
          promptTokens: 900,
          completionTokens: 600,
          certain: true,
        },
      ],
    });
    // The regression: /council sets the sitting, but the sitting was rendered
    // only in the branch that draws a conversation. On a new session the hero
    // branch is drawn instead, so the composer cleared and the screen did not
    // change -- and a council is convened before the work starts, which is a
    // new session every time. The feature was unreachable where it is meant to
    // be used.
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();

    await user.type(await screen.findByRole("textbox"), "/council rewrite the recorder");
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.submit(form as HTMLFormElement);

    expect(await screen.findByLabelText("Council")).toBeInTheDocument();
    expect(await screen.findByText("Put this to the council")).toBeInTheDocument();
    // And the hero is gone: the sitting replaces it rather than hiding behind
    // it.
    expect(screen.queryByText(HERO_GREETING)).toBeNull();
    // Nothing was sent to the runtime: a council convenes before any work.
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("prompt.submit", expect.anything());
  });

  it("opens the sitting a session is working under", async () => {
    // The way back from a session to its council did not exist. The lookup was
    // written and never called by anything, and the resume offer excluded
    // handed-over sittings because "those are reachable through their
    // session" -- which was true of nothing.
    mocks.councilCycleForSession.mockResolvedValue({
      id: "m1",
      request: "make the settings page faster",
      status: "executing",
    });
    mocks.councilCycle.mockResolvedValue({
      id: "m1",
      councilId: "mandate",
      request: "make the settings page faster",
      status: "executing",
      seats: [],
      questions: [],
      dissent: [],
      cuts: [],
      round: 0,
      modelCalls: 9,
      promptVersion: "council-v1",
      createdAt: "",
      updatedAt: "",
      mandate: {
        objective: "Cut settings load below 300ms",
        deliverable: [],
        constraints: [],
        acceptance: [],
        outOfScope: [],
        firstStep: "",
      },
      renderedPrompt: "THE RENDERED MANDATE",
    });
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    expect(
      await screen.findByText("This session is working under a council mandate."),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open the sitting" }));

    expect(await screen.findByLabelText("Council")).toBeInTheDocument();
    // Reopened, not re-run: it reads the mandate that exists.
    expect(mocks.councilConvene).not.toHaveBeenCalled();
  });

  it("says nothing when a session has no mandate behind it", async () => {
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() => expect(mocks.councilCycleForSession).toHaveBeenCalled());
    expect(screen.queryByText("This session is working under a council mandate.")).toBeNull();
  });

  it("offers a way back into a sitting that outlived its screen", async () => {
    // The mandate is a durable row; the view holding it is React state. So a
    // relaunch left a sitting that had already spent model calls alive in the
    // database and unreachable: /council only ever started a new one, billing
    // the same question twice.
    mocks.councilCycles.mockResolvedValue([
      { id: "m1", request: "make the settings page faster", status: "ready" },
    ]);
    mocks.councilCycle.mockResolvedValue({
      id: "m1",
      councilId: "mandate",
      request: "make the settings page faster",
      status: "ready",
      seats: [],
      questions: [],
      dissent: [],
      cuts: [],
      round: 0,
      modelCalls: 9,
      promptVersion: "council-v1",
      createdAt: "",
      updatedAt: "2026-08-29T06:47:44.000Z",
      mandate: {
        objective: "Cut settings load below 300ms",
        deliverable: [],
        constraints: [],
        acceptance: [],
        outOfScope: [],
        firstStep: "",
      },
      renderedPrompt: "THE RENDERED MANDATE",
    });
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    expect(
      await screen.findByText(/A council sitting is still open on "make the settings page faster"/),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Reopen it" }));
    expect(await screen.findByLabelText("Council")).toBeInTheDocument();
    // Reopened, not re-run: a resume reads the mandate that exists instead of
    // planning and paying for a second sitting.
    expect(mocks.councilPlan).not.toHaveBeenCalled();
    expect(mocks.councilConvene).not.toHaveBeenCalled();
  });

  it("shows an excerpt of a long request, not the document somebody pasted", async () => {
    // People put whole documents to the council. Rendered raw, a five-thousand
    // character request filled the screen on every new session and pushed the
    // banner's own buttons out of reach.
    const request = `ACQUA ALTA ${"scene ".repeat(400)}end`;
    mocks.councilCycles.mockResolvedValue([{ id: "m9", request, status: "questions" }]);
    render(<AgentWorkspace />);

    const banner = await screen.findByText(/A council sitting is still open on/);
    expect(banner.textContent?.length).toBeLessThan(160);
    expect(banner.textContent).toContain("ACQUA ALTA");
    expect(banner.textContent).toContain("…");
    // The whole thing is still reachable, just not painted across the page.
    expect(banner).toHaveAttribute("title", request);
    // And the way back is still there.
    expect(screen.getByRole("button", { name: "Reopen it" })).toBeInTheDocument();
  });

  it("stays dismissed when the workspace is remounted", async () => {
    // The workspace is mounted conditionally on the active view, so a trip to
    // the notes and back used to re-offer a sitting the user had just waved
    // away: a Dismiss button that undid itself the moment you looked away.
    mocks.councilCycles.mockResolvedValue([
      { id: "m-remount", request: "a request nobody wants back", status: "ready" },
    ]);
    const user = userEvent.setup();
    const first = render(<AgentWorkspace />);
    await screen.findByText(/A council sitting is still open/);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/A council sitting is still open/)).toBeNull();
    first.unmount();

    render(<AgentWorkspace />);
    await waitFor(() => expect(mocks.councilCycles).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/A council sitting is still open/)).toBeNull();
  });

  it("leaves a settled sitting alone", async () => {
    // Everything from `executing` on is reachable through its session, and a
    // failed one is not worth reopening. Offering those would turn the banner
    // into noise that appears forever.
    mocks.councilCycles.mockResolvedValue([
      { id: "m0", request: "already handed over", status: "executing" },
      { id: "m2", request: "gave up", status: "failed" },
    ]);
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    await waitFor(() => expect(mocks.councilCycles).toHaveBeenCalled());
    expect(screen.queryByText(/A council sitting is still open/)).toBeNull();
  });

  it("binds the session the mandate was handed to", async () => {
    // `submitHermesSession` returned the new session id only on the /image
    // path; every successful send resolved to undefined. The council reads
    // that value, so a hand-off that worked reported "the session could not be
    // started", left the sitting open on an error, and -- the part that
    // actually costs something -- never bound the session, so the verdict had
    // no way to find the work it was supposed to judge.
    //
    // council-sitting.test.tsx could not catch this: it hands the component an
    // `onHandOff` that resolves to a session id, which is exactly the thing
    // that was not true.
    const seats = [
      {
        id: "shape",
        name: "Shape",
        role: "position" as const,
        charge: "What is being asked for.",
        model: "glm",
        modelFamily: "glm",
      },
    ];
    mocks.councilPlan.mockResolvedValue({
      councilId: "mandate",
      seats,
      minModelCalls: 3,
      maxModelCalls: 6,
      reusedFamilies: [],
      reusedByChoice: false,
      calls: [],
    });
    const convened = {
      id: "m1",
      councilId: "mandate",
      request: "make the settings page faster",
      status: "ready",
      seats,
      questions: [],
      dissent: [],
      cuts: [],
      round: 0,
      modelCalls: 5,
      promptVersion: "council-v1",
      createdAt: "",
      updatedAt: "2026-08-29T00:00:00.000Z",
      mandate: {
        objective: "Cut settings load below 300ms",
        deliverable: [],
        constraints: [],
        acceptance: [{ statement: "It paints under 300ms", verifiedBy: "performance.now()" }],
        outOfScope: [],
        firstStep: "",
      },
      renderedPrompt: "THE RENDERED MANDATE",
    };
    mocks.councilConvene.mockResolvedValue(convened);
    mocks.councilCycle.mockResolvedValue(convened);
    mocks.councilBindSession.mockResolvedValue(convened);

    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();

    await user.type(await screen.findByRole("textbox"), "/council make the settings page faster");
    const form = document.querySelector(".agent-composer");
    fireEvent.submit(form as HTMLFormElement);
    await screen.findByLabelText("Council");

    await user.click(await screen.findByRole("button", { name: "Convene" }));
    await user.click(await screen.findByRole("button", { name: "Hand to the agent" }));

    // The mandate reached the runtime...
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: expect.any(String),
        text: "THE RENDERED MANDATE",
      }),
    );
    // ...and the sitting was bound to the session it created, which is what a
    // verdict later looks the work up by.
    await waitFor(() =>
      expect(mocks.councilBindSession).toHaveBeenCalledWith(
        expect.objectContaining({ mandateId: "m1", sessionId: expect.any(String) }),
      ),
    );
    expect(
      screen.queryByText("The session could not be started, so the mandate was not handed over."),
    ).toBeNull();
  });

  it("does not intercept /image while image generation is hidden", async () => {
    const user = userEvent.setup();
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    const composer = await screen.findByRole("textbox");
    await user.type(composer, "/image a red bicycle");
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.submit(form as HTMLFormElement);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Image generation is not available.",
    );
    expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("prompt.submit", expect.anything());
    expect(mocks.generateImage).not.toHaveBeenCalled();
    expect(mocks.importHermesBridgeFileBytes).not.toHaveBeenCalled();
  });

  it("chooses one preferred image when paste exposes multiple representations", async () => {
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    mocks.importHermesBridgeFileBytes.mockResolvedValueOnce({
      name: "image.png",
      path: "/Users/alex/Library/Application Support/co.opensoftware.june/hermes/workspace/uploads/image.png",
      rootLabel: "Workspace",
      size: 3,
      previewDataUrl: "data:image/png;base64,preview",
    });

    const tiff = new File(["tiff"], "image.tiff", { type: "image/tiff" });
    const png = new File(["png"], "image.png", { type: "image/png" });
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.paste(form as HTMLFormElement, {
      clipboardData: {
        items: [
          {
            kind: "file",
            type: "image/tiff",
            getAsFile: () => tiff,
          },
          {
            kind: "file",
            type: "image/png",
            getAsFile: () => png,
          },
        ],
        files: [],
      },
    });

    expect(await screen.findByText("image.png")).toBeInTheDocument();
    expect(mocks.importHermesBridgeFileBytes).toHaveBeenCalledTimes(1);
    expect(mocks.importHermesBridgeFileBytes).toHaveBeenCalledWith(
      "image.png",
      expect.any(Uint8Array),
    );
  });

  it("ignores pasted image formats that cannot preview as attachments", async () => {
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    const svg = new File(["<svg />"], "diagram.svg", {
      type: "image/svg+xml",
    });
    const form = document.querySelector(".agent-composer");
    expect(form).not.toBeNull();
    fireEvent.paste(form as HTMLFormElement, {
      clipboardData: {
        items: [
          {
            kind: "file",
            type: "image/svg+xml",
            getAsFile: () => svg,
          },
        ],
        files: [],
      },
    });

    expect(mocks.importHermesBridgeFileBytes).not.toHaveBeenCalled();
    expect(screen.queryByText("diagram.svg")).not.toBeInTheDocument();
  });

  it("keeps a re-sent duplicate message and the running state against older identical history", async () => {
    const user = userEvent.setup();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "continue",
        timestamp: "2026-06-04T12:00:00.000Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "older answer",
        timestamp: "2026-06-04T12:00:01.000Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("older answer")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "continue");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "continue",
      }),
    );

    // The just-sent message must not be swallowed by the older identical one.
    expect(screen.getAllByText("continue")).toHaveLength(2);
    expect(screen.getByText("Thinking…")).toBeInTheDocument();

    // Let the working-gated poll (2.5s) refresh against the same old
    // history: the new pending "continue" must survive and the run must not
    // be marked finished against the old answer.
    const refreshCallsBefore = mocks.listHermesSessionMessages.mock.calls.length;
    await waitFor(
      () =>
        expect(mocks.listHermesSessionMessages.mock.calls.length).toBeGreaterThan(
          refreshCallsBefore,
        ),
      { timeout: 4000 },
    );
    // Give the refresh's state updates time to land before asserting.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 150));
    });
    expect(screen.getAllByText("continue")).toHaveLength(2);
    expect(screen.getByText("Thinking…")).toBeInTheDocument();
  });

  it("resumes working state when the latest persisted message is a recent user prompt", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "long running task",
        timestamp: new Date(Date.now() - 60_000).toISOString(),
      },
    ]);

    render(<AgentWorkspace />);

    // A remount mid-run (navigation away and back) re-arms the working state
    // and poll instead of leaving the conversation frozen.
    expect(await screen.findByText("long running task")).toBeInTheDocument();
    expect(await screen.findByText("Thinking…")).toBeInTheDocument();
  });

  it("does not resume working state for a stale session that ended on a user message", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "thanks!",
        timestamp: "2026-06-01T12:00:00.000Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(await screen.findByText("thanks!")).toBeInTheDocument();
    expect(screen.queryByText("Thinking…")).toBeNull();
  });

  it("refreshes the session list after an event-driven new session run", async () => {
    render(<AgentWorkspace />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    const callsBefore = mocks.listHermesSessions.mock.calls.length;

    window.dispatchEvent(
      new CustomEvent(AGENT_NEW_SESSION_EVENT, {
        detail: { prompt: "write a project update" },
      }),
    );

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "write a project update",
      }),
    );
    // The mount-time listener must call through to the latest handlers — a
    // first-render closure would no-op loadHermesSessions (bridge not yet
    // running) and the sidebar would never refresh.
    await waitFor(() =>
      expect(mocks.listHermesSessions.mock.calls.length).toBeGreaterThan(callsBefore),
    );
  });

  it("holds session broadcasts until the first fetch lands", async () => {
    const sessionDetails: AgentSessionsChangedDetail[] = [];
    const onSessionsChanged = (event: Event) =>
      sessionDetails.push((event as CustomEvent<AgentSessionsChangedDetail>).detail);
    window.addEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);

    // First click after app launch: the workspace mounts seeded with only the
    // clicked session while listHermesSessions is still in flight. The sidebar
    // replaces its list wholesale with each broadcast, so a pre-fetch
    // broadcast would collapse it to one row and flicker it back.
    let resolveSessions: (sessions: (typeof existingSession)[]) => void = () => undefined;
    mocks.listHermesSessions.mockImplementation(
      () =>
        new Promise<(typeof existingSession)[]>((resolve) => {
          resolveSessions = resolve;
        }),
    );
    const clickedSession = {
      id: "session-2",
      title: "Clicked session",
      preview: "Clicked preview",
      last_active: "2026-06-05T12:00:00Z",
    };

    try {
      render(<AgentWorkspace initialSession={clickedSession} />);

      await waitFor(() => expect(mocks.listHermesSessions).toHaveBeenCalled());
      expect(sessionDetails).toEqual([]);

      await act(async () => {
        resolveSessions([clickedSession, existingSession]);
      });

      await waitFor(() => expect(sessionDetails.length).toBeGreaterThan(0));
      expect(sessionDetails[0].sessions.map((session) => session.id)).toEqual([
        "session-2",
        "session-1",
      ]);
      expect(sessionDetails[0].selectedSessionId).toBe("session-2");
    } finally {
      window.removeEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);
    }
  });

  it("scrubs working state when deleting the selected session from the session bar", async () => {
    const user = userEvent.setup();
    const sessionDetails: AgentSessionsChangedDetail[] = [];
    const onSessionsChanged = (event: Event) =>
      sessionDetails.push((event as CustomEvent<AgentSessionsChangedDetail>).detail);
    window.addEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);

    try {
      render(<AgentWorkspace />);
      expect(await screen.findByText("Existing session")).toBeInTheDocument();

      await user.type(screen.getByRole("textbox"), "do something long");
      await user.click(screen.getByRole("button", { name: "Send message" }));
      await waitFor(() => expect(sessionDetails.at(-1)?.workingSessionIds).toContain("session-1"));

      mocks.listHermesSessions.mockResolvedValue([]);
      await user.click(screen.getByRole("button", { name: "Session actions" }));
      await user.click(screen.getByRole("menuitem", { name: "Delete session" }));

      await waitFor(() => expect(mocks.deleteHermesSession).toHaveBeenCalledWith("session-1"));
      await waitFor(() => {
        const last = sessionDetails.at(-1);
        expect(last?.workingSessionIds).toEqual([]);
        expect(last?.sessions.map((session) => session.id)).not.toContain("session-1");
      });
    } finally {
      window.removeEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);
    }
  });

  it("launches a session immediately from a run shortcut", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    // rand() of 0 keeps the rotating hero suggestions in curated pool order,
    // so the leading window (incl. "Catch up on recent files") is what renders.
    const randomSpy = vi.spyOn(Math, "random").mockReturnValue(0);
    try {
      render(<AgentWorkspace />);
      const user = userEvent.setup();

      await user.click(await screen.findByRole("button", { name: /Catch up on recent files/ }));

      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith(
          "prompt.submit",
          expect.objectContaining({
            text: expect.stringContaining("changed in the last week"),
          }),
        ),
      );
    } finally {
      randomSpy.mockRestore();
    }
  });

  it("opens the conversation while a typed submit creates the session", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    // Hold session.create open so the optimistic handoff is observable: the
    // user should land in the conversation immediately instead of waiting for
    // the runtime session to be created.
    let releaseCreate: (() => void) | undefined;
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return new Promise((resolve) => {
          releaseCreate = () =>
            resolve({
              session_id: "runtime-session-2",
              stored_session_id: "session-2",
            });
        });
      }
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    await user.type(await screen.findByRole("textbox"), "first task");
    await user.click(screen.getByRole("button", { name: "Start session" }));

    await waitFor(() => expect(releaseCreate).toBeDefined());
    await waitFor(() => expect(screen.queryByText(HERO_GREETING)).not.toBeInTheDocument());
    expect(screen.getAllByText("first task").length).toBeGreaterThan(0);
    expect(mocks.listHermesSessionMessages).not.toHaveBeenCalledWith(
      expect.stringMatching(/^pending:new-session:/),
    );

    act(() => releaseCreate?.());

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({
          session_id: "runtime-session-2",
          text: "first task",
        }),
      ),
    );
    expect(screen.getAllByText("first task").length).toBeGreaterThan(0);
  });

  it("waits for the bridge session before selecting a new persisted Hermes session", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    let bridgeSessionPersisted = false;
    let releaseEnsure: (() => void) | undefined;
    mocks.ensureHermesBridgeSession.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          releaseEnsure = () => {
            bridgeSessionPersisted = true;
            resolve({});
          };
        }),
    );
    mocks.listHermesSessionMessages.mockImplementation(async (sessionId: string) => {
      if (sessionId === "session-2" && !bridgeSessionPersisted) {
        throw new Error('Hermes API returned 404 Not Found: {"detail":"Session not found"}');
      }
      return [];
    });

    const user = userEvent.setup();
    render(<AgentWorkspace />);

    await user.type(await screen.findByRole("textbox"), "first task");
    await user.click(screen.getByRole("button", { name: "Start session" }));

    await waitFor(() =>
      expect(mocks.ensureHermesBridgeSession).toHaveBeenCalledWith(
        expect.objectContaining({ sessionId: "session-2" }),
      ),
    );
    expect(releaseEnsure).toBeDefined();

    vi.useFakeTimers();
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(3000);
        await Promise.resolve();
      });

      expect(mocks.listHermesSessionMessages).not.toHaveBeenCalledWith("session-2");
      expect(screen.queryByText(/Hermes API returned 404/)).toBeNull();

      act(() => releaseEnsure?.());
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-2",
        text: "first task",
      }),
    );
    await waitFor(() => expect(mocks.listHermesSessionMessages).toHaveBeenCalledWith("session-2"));
    expect(screen.queryByText(/Hermes API returned 404/)).toBeNull();
  });

  it("restores the hero when optimistic session creation fails", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const sessionDetails: AgentSessionsChangedDetail[] = [];
    const onSessionsChanged = (event: Event) =>
      sessionDetails.push((event as CustomEvent<AgentSessionsChangedDetail>).detail);
    window.addEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);

    let rejectCreate: (() => void) | undefined;
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.create") {
        return new Promise((_, reject) => {
          rejectCreate = () => reject(new Error("create failed"));
        });
      }
      return Promise.resolve({});
    });

    try {
      const user = userEvent.setup();
      render(<AgentWorkspace />);

      await user.type(await screen.findByRole("textbox"), "first task");
      await user.click(screen.getByRole("button", { name: "Start session" }));

      await waitFor(() => expect(rejectCreate).toBeDefined());
      await waitFor(() => expect(screen.queryByText(HERO_GREETING)).not.toBeInTheDocument());
      expect(screen.getAllByText("first task").length).toBeGreaterThan(0);

      act(() => rejectCreate?.());

      expect(await screen.findByText(HERO_GREETING)).toBeInTheDocument();
      expect(screen.getByText(/create failed/)).toBeInTheDocument();
      await waitFor(() =>
        expect(screen.getByRole("textbox").textContent ?? "").toContain("first task"),
      );
      expect(mocks.listHermesSessionMessages).not.toHaveBeenCalledWith(
        expect.stringMatching(/^pending:new-session:/),
      );
      expect(
        sessionDetails.some(
          (detail) =>
            detail.selectedSessionId?.startsWith("pending:new-session:") ||
            detail.sessions.some((session) => session.id.startsWith("pending:new-session:")),
        ),
      ).toBe(false);
    } finally {
      window.removeEventListener(AGENT_SESSIONS_CHANGED_EVENT, onSessionsChanged);
    }
  });

  it("prefills the composer from a prefill shortcut without submitting", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const randomSpy = vi.spyOn(Math, "random").mockReturnValue(0);
    try {
      render(<AgentWorkspace />);
      const user = userEvent.setup();

      await user.click(await screen.findByRole("button", { name: /Research a topic/ }));

      const composer = screen.getByRole("textbox");
      await waitFor(() => expect(composer.textContent ?? "").toContain("Research <topic>"));
      expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("prompt.submit", expect.anything());
    } finally {
      randomSpy.mockRestore();
    }
  });

  it("opens the hero model catalog in a contained second-layer surface", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    mocks.listVeniceModels.mockResolvedValue({
      mode: "generation",
      modelType: "text",
      selectedModel: "zai-org-glm-5-2",
      models: [
        {
          provider: "venice",
          id: "zai-org-glm-5-2",
          name: "GLM 5.2",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "kimi-k2-6",
          name: "Kimi K2.6",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "zai-org-glm-5-1",
          name: "GLM 5.1",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: ["functionCalling"],
        },
        {
          provider: "venice",
          id: "tool-less",
          name: "Tool-less model",
          modelType: "text",
          privacy: "private",
          traits: [],
          capabilities: [],
        },
      ],
    });
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
    const dialog = await screen.findByRole("dialog", {
      name: "Choose text model",
    });
    await user.click(within(dialog).getByRole("button", { name: "All models" }));

    const panel = await screen.findByRole("group", { name: "All text models" });
    expect(panel.firstElementChild).toHaveClass("agent-composer-model-surface");
    expect(within(panel).getByRole("textbox", { name: "Search models" })).toBeInTheDocument();
    expect(within(panel).getByRole("option", { name: /GLM 5.1/ })).toBeInTheDocument();
    expect(
      within(panel).queryByRole("option", { name: /Tool-less model/ }),
    ).not.toBeInTheDocument();
  });

  it("starts a new session unrestricted only after the explicit opt-in", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    // The picker rests on Sandboxed for a fresh hero.
    const trigger = await screen.findByRole("button", { name: "Sandboxed" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    // Submitting without the opt-in must not touch the runtime's mode — the
    // running sandboxed bridge is reused as-is.
    await user.type(screen.getByRole("textbox"), "first task");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: "first task" }),
      ),
    );
    expect(mocks.startHermesBridge).not.toHaveBeenCalled();

    // Re-entering the hero re-arms the picker to Sandboxed. Choosing
    // Unrestricted from the menu routes through the confirm dialog before
    // arming; submitting then restarts the runtime unsandboxed.
    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });
    const rearmed = await screen.findByRole("button", { name: "Sandboxed" });
    await user.click(rearmed);
    await user.click(screen.getByRole("menuitemradio", { name: /^Unrestricted/ }));
    expect(
      screen.queryByRole("menu", { name: "What can Sub Rosa change?" }),
    ).not.toBeInTheDocument();
    // Not armed until the dialog confirms.
    expect(screen.getByRole("button", { name: "Sandboxed" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Turn on Unrestricted" }));
    expect(screen.getByRole("button", { name: "Unrestricted" })).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "risky task");
    await user.click(screen.getByRole("button", { name: "Start session" }));

    await waitFor(() =>
      expect(mocks.startHermesBridge).toHaveBeenCalledWith({ fullMode: true, workingDir: null }),
    );

    // The confirm is once per app session: with the acknowledgment stored,
    // the next arm goes straight through without the dialog.
    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });
    await user.click(await screen.findByRole("button", { name: "Sandboxed" }));
    await user.click(screen.getByRole("menuitemradio", { name: /^Unrestricted/ }));
    expect(screen.queryByRole("button", { name: "Turn on Unrestricted" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Unrestricted" })).toBeInTheDocument();
  });

  it("moves focus into the sandbox menu and restores it on close", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    render(<AgentWorkspace />);

    const trigger = await screen.findByRole("button", { name: "Sandboxed" });
    await user.click(trigger);

    const firstOption = screen.getByRole("menuitemradio", {
      name: /^Sandboxed/,
    });
    expect(firstOption).toHaveFocus();

    await user.keyboard("{Escape}");

    await waitFor(() =>
      expect(
        screen.queryByRole("menu", { name: "What can Sub Rosa change?" }),
      ).not.toBeInTheDocument(),
    );
    expect(trigger).toHaveFocus();
  });

  it("shows the unrestricted badge only on sessions that opted in", async () => {
    window.localStorage.setItem(
      "june.agent.unrestrictedSessions",
      JSON.stringify({ "session-1": true }),
    );

    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Unrestricted")).toBeInTheDocument();
    expect(screen.getByLabelText(/Unrestricted - This session runs without/)).toBeInTheDocument();
  });

  it("keeps the badge off a sandboxed session even while the runtime is unsandboxed", async () => {
    // Another session's opt-in has the unrestricted runtime up; this session
    // never opted in, and its sends route to the sandboxed process — no badge.
    mocks.hermesBridgeStatus.mockResolvedValue({
      running: true,
      connection: {
        port: 61234,
        wsUrl: "ws://127.0.0.1:61234",
        fullMode: true,
      },
    });

    render(<AgentWorkspace initialSession={existingSession} />);

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    expect(screen.queryByText("Unrestricted")).not.toBeInTheDocument();
  });

  it("restores the sandbox before a follow-up to a session that never opted in", async () => {
    const user = userEvent.setup();
    // The runtime is still unsandboxed from another session's opt-in.
    mocks.hermesBridgeStatus.mockResolvedValue({
      running: true,
      connection: {
        port: 61234,
        wsUrl: "ws://127.0.0.1:61234",
        fullMode: true,
      },
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "hello");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    // The send brings up the sandboxed process for this session — the
    // unrestricted one (and its in-flight work) is left alone.
    await waitFor(() =>
      expect(mocks.startHermesBridge).toHaveBeenCalledWith({
        fullMode: false,
        workingDir: undefined,
      }),
    );
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: "hello" }),
      ),
    );
  });

  it("keeps an opted-in session unrestricted across follow-ups", async () => {
    const user = userEvent.setup();
    window.localStorage.setItem(
      "june.agent.unrestrictedSessions",
      JSON.stringify({ "session-1": true }),
    );
    // The runtime has since dropped back to the sandbox (relaunch, or a
    // sandboxed session ran in between).
    mocks.hermesBridgeStatus.mockResolvedValue({
      running: true,
      connection: { port: 61234, wsUrl: "ws://127.0.0.1:61234" },
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "continue");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.startHermesBridge).toHaveBeenCalledWith({ fullMode: true, workingDir: null }),
    );
  });

  it("serves both modes concurrently — neither runtime is torn down", async () => {
    const user = userEvent.setup();
    // session-1 opted into Unrestricted; both runtime processes are up.
    window.localStorage.setItem(
      "june.agent.unrestrictedSessions",
      JSON.stringify({ "session-1": true }),
    );
    const sandboxedConnection = {
      port: 61234,
      wsUrl: "ws://127.0.0.1:61234",
      fullMode: false,
    };
    const unrestrictedConnection = {
      port: 61235,
      wsUrl: "ws://127.0.0.1:61235",
      fullMode: true,
    };
    mocks.hermesBridgeStatus.mockResolvedValue({
      running: true,
      connection: sandboxedConnection,
      connections: [sandboxedConnection, unrestrictedConnection],
    });

    render(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    // Follow-up to the unrestricted session rides its own gateway.
    await user.type(screen.getByRole("textbox"), "continue");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: "continue" }),
      ),
    );

    // A fresh sandboxed session starts alongside it on the other gateway.
    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, {
          detail: { prompt: "new sandboxed work" },
        }),
      );
    });
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: "new sandboxed work" }),
      ),
    );

    // Both processes were already up: no start call, one socket per mode,
    // and crucially nothing closed the other mode's gateway mid-flight.
    expect(mocks.startHermesBridge).not.toHaveBeenCalled();
    const connectedUrls = mocks.gatewayInstances.flatMap((instance) =>
      instance.connect.mock.calls.map((call) => call[0]),
    );
    expect(connectedUrls).toContain("ws://127.0.0.1:61235");
    expect(connectedUrls).toContain("ws://127.0.0.1:61234");
    for (const instance of mocks.gatewayInstances) {
      expect(instance.close).not.toHaveBeenCalled();
    }
  });

  it("arms a working folder for the new session and requires it at start", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    mocks.openDialog.mockResolvedValue("/Users/me/Projects/demo-raw");
    mocks.validateAgentWorkingDir.mockResolvedValue({
      path: "/Users/me/Projects/demo",
      displayName: "demo",
      broad: false,
    });
    render(<AgentWorkspace />);

    // The chip rests on the app workspace for a fresh hero.
    const trigger = await screen.findByRole("button", { name: "App workspace" });
    await user.click(trigger);
    await user.click(screen.getByRole("menuitem", { name: /Choose folder/ }));

    // The raw pick goes through backend validation; the chip shows the
    // CANONICAL folder's name, never the raw dialog value.
    await screen.findByRole("button", { name: "demo" });
    expect(mocks.validateAgentWorkingDir).toHaveBeenCalledWith("/Users/me/Projects/demo-raw");

    await user.type(screen.getByRole("textbox"), "work in my project");
    await user.click(screen.getByRole("button", { name: "Start session" }));
    // The live process serves the default workspace, so requiring the
    // folder restarts that mode's runtime into it.
    await waitFor(() =>
      expect(mocks.startHermesBridge).toHaveBeenCalledWith({
        fullMode: false,
        workingDir: "/Users/me/Projects/demo",
      }),
    );
    // The new session records the folder for its follow-ups (keyed by the
    // stored session id the gateway's session.create returned).
    await waitFor(() =>
      expect(
        JSON.parse(window.localStorage.getItem("june.agent.sessionWorkingDirs") ?? "{}"),
      ).toMatchObject({ "session-2": "/Users/me/Projects/demo" }),
    );
  });

  it("opens the folder picker at once when a new chat is asked to (the Code space's first launch)", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    mocks.openDialog.mockResolvedValue("/Users/me/Projects/demo-raw");
    mocks.validateAgentWorkingDir.mockResolvedValue({
      path: "/Users/me/Projects/demo",
      displayName: "demo",
      broad: false,
    });
    render(<AgentWorkspace />);
    await screen.findByRole("button", { name: "App workspace" });
    expect(mocks.openDialog).not.toHaveBeenCalled();
    act(() => {
      window.dispatchEvent(
        new CustomEvent(AGENT_NEW_SESSION_EVENT, { detail: { pickFolder: true } }),
      );
    });
    // The same picker, the same backend validation, the same chip.
    await screen.findByRole("button", { name: "demo" });
    expect(mocks.openDialog).toHaveBeenCalledTimes(1);
    expect(mocks.openDialog).toHaveBeenCalledWith(
      expect.objectContaining({ directory: true, multiple: false }),
    );
    expect(mocks.validateAgentWorkingDir).toHaveBeenCalledWith("/Users/me/Projects/demo-raw");
  });

  it("opens no picker for an ordinary new chat", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    render(<AgentWorkspace />);
    await screen.findByRole("button", { name: "App workspace" });
    act(() => {
      window.dispatchEvent(new CustomEvent(AGENT_NEW_SESSION_EVENT));
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(mocks.openDialog).not.toHaveBeenCalled();
  });

  it("confirms a broad folder before arming it", async () => {
    window.sessionStorage.setItem(
      AGENT_NEW_SESSION_PENDING_KEY,
      JSON.stringify({ createdAt: Date.now() }),
    );
    const user = userEvent.setup();
    mocks.openDialog.mockResolvedValue("/Users/me/Documents");
    mocks.validateAgentWorkingDir.mockResolvedValue({
      path: "/Users/me/Documents",
      displayName: "Documents",
      broad: true,
    });
    render(<AgentWorkspace />);

    await user.click(await screen.findByRole("button", { name: "App workspace" }));
    await user.click(screen.getByRole("menuitem", { name: /Choose folder/ }));

    // Broad picks (Documents, Desktop, Downloads) confirm before arming.
    const dialog = await screen.findByRole("dialog", { name: "Use a broad folder?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "App workspace" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "App workspace" }));
    await user.click(screen.getByRole("menuitem", { name: /Choose folder/ }));
    const again = await screen.findByRole("dialog", { name: "Use a broad folder?" });
    await user.click(within(again).getByRole("button", { name: "Use this folder" }));
    expect(await screen.findByRole("button", { name: "Documents" })).toBeInTheDocument();
  });

  it("falls back to the app workspace when the session's folder is gone", async () => {
    // The session recorded a folder that no longer resolves (deleted,
    // unmounted drive): the start call refuses it, the send retries in the
    // default workspace, a notice explains — and the record survives so a
    // restored folder re-applies on a later send.
    window.localStorage.setItem(
      "june.agent.sessionWorkingDirs",
      JSON.stringify({ "session-1": "/Users/me/Projects/gone" }),
    );
    const user = userEvent.setup();
    mocks.startHermesBridge.mockRejectedValueOnce({
      code: "working_dir_unavailable",
      message: "The working folder can't be opened right now.",
    });
    render(<AgentWorkspace initialSession={existingSession} />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    // The session bar shows the recorded folder; clicking it reveals it.
    await user.click(screen.getByRole("button", { name: "gone" }));
    expect(mocks.revealAgentWorkingDir).toHaveBeenCalledWith("/Users/me/Projects/gone");

    await user.type(screen.getByRole("textbox"), "continue");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith(
        "prompt.submit",
        expect.objectContaining({ text: "continue" }),
      ),
    );

    // The folder was required once and refused. The backend refuses BEFORE
    // stopping the mode's process, so the fallback finds the running
    // default-workspace runtime still live and reuses it — no second start.
    expect(mocks.startHermesBridge).toHaveBeenCalledTimes(1);
    expect(mocks.startHermesBridge).toHaveBeenCalledWith({
      fullMode: false,
      workingDir: "/Users/me/Projects/gone",
    });
    expect(await screen.findByText(/isn't available right now/)).toBeInTheDocument();
    expect(
      JSON.parse(window.localStorage.getItem("june.agent.sessionWorkingDirs") ?? "{}")["session-1"],
    ).toBe("/Users/me/Projects/gone");
  });

  it("explains a busy rejection and removes the ghost bubble", async () => {
    const user = userEvent.setup();
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (method === "prompt.submit") {
        return Promise.reject(new HermesGatewayError("session busy", 4009));
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    const composer = screen.getByRole("textbox");
    await user.type(composer, "are the subagents using my CLI?");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "are the subagents using my CLI?",
      }),
    );
    // The user learns what's happening in plain language, not "session busy".
    expect(
      await screen.findByText(/Sub Rosa is still working on the previous message/),
    ).toBeInTheDocument();
    // The rejected prompt never entered the session: no optimistic bubble
    // lingers in the transcript (it would render below later persisted
    // messages as a send the agent ignored), and the draft comes back.
    expect(document.querySelector(".agent-user-turn")).toBeNull();
    expect(composer).toHaveTextContent("are the subagents using my CLI?");
    // The previous turn is still running, so the live listener stays attached.
    expect(mocks.gatewayEventHandlers.size).toBe(1);
  });

  it("offers retry and dismiss on a connection-shaped error banner", async () => {
    const user = userEvent.setup();
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      if (method === "prompt.submit") {
        return Promise.reject(new Error("Hermes gateway is not connected."));
      }
      return Promise.resolve({});
    });

    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "hello");
    await user.click(screen.getByRole("button", { name: "Send message" }));

    expect(await screen.findByText("Hermes gateway is not connected.")).toBeInTheDocument();
    // Connection-shaped failures are the retryable ones — reconnecting can fix
    // them, unlike one-off action failures which only offer dismiss.
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("Hermes gateway is not connected.")).toBeNull();
  });

  it("re-sends the last user message when a busy turn's Try again is clicked", async () => {
    const user = userEvent.setup();
    // A persisted turn that died on an upstream saturation error renders as the
    // upstream-busy notice, which now carries a one-tap resend.
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "Compare these three sites",
        timestamp: "2026-06-10T10:00:00Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "model_infra_saturated",
        timestamp: "2026-06-10T10:00:01Z",
      },
    ]);

    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    // Retry re-asks the last user message verbatim, without a retype.
    await user.click(await screen.findByRole("button", { name: "Try again" }));

    await waitFor(() =>
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "Compare these three sites",
      }),
    );
  });

  it("renders an out-of-credits notice with an upgrade action instead of the raw 402 error", async () => {
    const user = userEvent.setup();
    mocks.carpeDiemOpenDashboard.mockResolvedValue(undefined);
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "How are the subagents doing",
        timestamp: "2026-06-10T10:00:00Z",
      },
      {
        id: "m2",
        role: "assistant",
        content:
          "Error: Error code: 402 - {'data': None, 'success': False, 'error_code': 4301, 'message': 'insufficient_credits'}",
        timestamp: "2026-06-10T10:00:01Z",
      },
    ]);

    render(<AgentWorkspace />);

    expect(
      await screen.findByText(/Sub Rosa stopped because your balance ran out/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Error code: 402/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Add credits" }));
    expect(mocks.carpeDiemOpenDashboard).toHaveBeenCalledOnce();
  });

  it("renders an out-of-credits notice with a top-up action for subscribed users", async () => {
    const user = userEvent.setup();
    const onTopUp = vi.fn();
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "m1",
        role: "user",
        content: "How are the subagents doing",
        timestamp: "2026-06-10T10:00:00Z",
      },
      {
        id: "m2",
        role: "assistant",
        content:
          "Error: Error code: 402 - {'data': None, 'success': False, 'error_code': 4301, 'message': 'insufficient_credits'}",
        timestamp: "2026-06-10T10:00:01Z",
      },
    ]);

    render(<AgentWorkspace onTopUp={onTopUp} topUpLabel="Top up credits" />);

    expect(
      await screen.findByText(/Sub Rosa stopped because your balance ran out/),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Upgrade" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Top up credits" }));
    expect(onTopUp).toHaveBeenCalledOnce();
    expect(mocks.carpeDiemOpenDashboard).not.toHaveBeenCalled();
  });

  it("shows every error surface via the __agentErrors() dev handle", async () => {
    const agentErrors = (window as unknown as { __agentErrors: (show?: boolean) => string })
      .__agentErrors;
    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    act(() => void agentErrors());

    try {
      expect(await screen.findByText("Agent error gallery")).toBeInTheDocument();
      // Turn-level samples from the catalog (section label + the card itself)…
      expect(screen.getAllByText("Out of credits").length).toBeGreaterThan(0);
      expect(screen.getByRole("button", { name: "Add credits" })).toBeInTheDocument();
      // …plus the forced chrome samples the turn gallery can't represent.
      expect(screen.getByText("Could not connect to Hermes gateway.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
      expect(
        screen.getByText(/Sub Rosa is still working on the previous message/),
      ).toBeInTheDocument();
    } finally {
      // Always reset the module-level desired state — a failure here must not
      // leave the gallery on and cascade into later workspace mounts.
      act(() => void agentErrors(false));
    }
    await waitFor(() => expect(screen.queryByText("Agent error gallery")).toBeNull());
  });

  it("does not let a stale message fetch erase a newer follow-up", async () => {
    // The selection effect, working poll, and terminal-event refresh all
    // fetch session messages without awaiting each other. A slow fetch that
    // started first can resolve last; applying it as a whole-list overwrite
    // used to erase the follow-up the newer fetch had just persisted (and
    // whose optimistic bubble was dropped at that point) — the user's
    // message visibly vanished until a later refresh restored it.
    const user = userEvent.setup();
    const oldHistory = [
      {
        id: "m1",
        role: "user",
        content: "previous request",
        timestamp: "2026-06-04T12:00:00.000Z",
      },
      {
        id: "m2",
        role: "assistant",
        content: "previous answer",
        timestamp: "2026-06-04T12:00:01.000Z",
      },
    ];
    let resolveStale: (value: unknown) => void = () => {};
    const stale = new Promise((resolve) => {
      resolveStale = resolve;
    });
    mocks.listHermesSessionMessages
      .mockImplementationOnce(() => stale) // the mount-selection fetch hangs
      .mockImplementation(async () => [
        ...oldHistory,
        {
          id: "m3",
          role: "user",
          content: "follow up while racing",
          timestamp: new Date().toISOString(),
        },
        {
          id: "m4",
          role: "assistant",
          content: "raced reply",
          timestamp: new Date().toISOString(),
        },
      ]);
    mocks.gatewayRequest.mockImplementation((method: string) => {
      if (method === "session.resume") {
        return Promise.resolve({ session_id: "runtime-session-1" });
      }
      return Promise.resolve({});
    });
    // Hold the submit just before completion so the working poll's interval
    // is created on the fake clock (a real-clock interval can't be advanced).
    let resolveEnsureSession: (value: unknown) => void = () => {};
    mocks.ensureHermesBridgeSession.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveEnsureSession = resolve;
        }),
    );

    render(<AgentWorkspace />);
    expect(await screen.findByText("Existing session")).toBeInTheDocument();

    await user.type(screen.getByRole("textbox"), "follow up while racing");
    await user.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(mocks.ensureHermesBridgeSession).toHaveBeenCalled());

    vi.useFakeTimers();
    try {
      await act(async () => {
        resolveEnsureSession({});
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(mocks.gatewayRequest).toHaveBeenCalledWith("prompt.submit", {
        session_id: "runtime-session-1",
        text: "follow up while racing",
      });

      // The working poll's refresh applies the newer history (follow-up +
      // reply persisted; the optimistic bubble is dropped against it).
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2500);
      });
      expect(screen.getByText("raced reply")).toBeInTheDocument();

      // The stale mount-time fetch finally resolves — without per-session
      // fetch ordering this overwrote the list and the follow-up vanished.
      await act(async () => {
        resolveStale(oldHistory);
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(screen.getByText("follow up while racing")).toBeInTheDocument();
      expect(screen.getByText("raced reply")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  // Last in the suite: mounting the workspace kicks off bridge/session
  // bootstrap promises that can leak into a later test's pending-session
  // flow, so nothing runs after this one.
  it("renders origin crumbs and back arrow in the sticky session bar", async () => {
    const onBack = vi.fn();
    const onOpenProjects = vi.fn();
    render(
      <AgentWorkspace
        initialSession={existingSession}
        origin={{
          backLabel: "Back to June",
          onBack,
          crumbs: [
            { label: "Projects", onClick: onOpenProjects },
            { label: "June", onClick: onBack },
          ],
        }}
      />,
    );

    expect(await screen.findByText("Existing session")).toBeInTheDocument();
    expect(screen.getByText("Projects")).toBeInTheDocument();
    expect(screen.getByText("June")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Back to June" }));
    expect(onBack).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Projects" }));
    expect(onOpenProjects).toHaveBeenCalled();
  });

  // Feature 10: a model change must reach the LIVE session through Hermes
  // command.dispatch (/model …), not just rewrite the default — and the UI must
  // never claim the running session switched unless Hermes accepted it.
  describe("active-session model switching (feature 10)", () => {
    const toolCapableCatalog = [
      {
        provider: "venice",
        id: "zai-org-glm-5-2",
        name: "GLM 5.2",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
      {
        provider: "venice",
        id: "kimi-k2-6",
        name: "Kimi K2.6",
        modelType: "text",
        privacy: "private",
        traits: [],
        capabilities: ["functionCalling"],
      },
    ];

    it("dispatches /model to the open session and confirms the switch", async () => {
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: toolCapableCatalog,
      });
      mocks.setVeniceModel.mockResolvedValue(undefined);
      const user = userEvent.setup();

      render(<AgentWorkspace initialSession={existingSession} />);

      await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
      const dialog = await screen.findByRole("dialog", {
        name: "Choose text model",
      });
      await user.click(within(dialog).getByRole("option", { name: /Kimi K2\.6/ }));

      // The model is overridden for this chat only. The bridge session ensure
      // path is title-only, so model changes are not persisted through REST.
      expect(mocks.ensureHermesBridgeSession).not.toHaveBeenCalledWith({
        sessionId: "session-1",
        model: "kimi-k2-6",
      });
      // The global default is left untouched.
      expect(mocks.setVeniceModel).not.toHaveBeenCalled();
      // …AND the live session is switched on its RUNTIME id through
      // config.set (command.dispatch refuses `/model` on the pinned gateway).
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith("config.set", {
          session_id: "runtime-session-1",
          key: "model",
          value: "kimi-k2-6 --session",
        }),
      );
      expect(await screen.findByText("Switched this session to Kimi K2.6.")).toBeInTheDocument();
    });

    it("dispatches /model from the composer slash command", async () => {
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: toolCapableCatalog,
      });
      const user = userEvent.setup();

      render(<AgentWorkspace initialSession={existingSession} />);

      const composer = await screen.findByRole("textbox", {
        name: "Message Sub Rosa",
      });
      await user.type(composer, "/model kimi");
      await user.click(screen.getByRole("button", { name: "Send message" }));

      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith("config.set", {
          session_id: "runtime-session-1",
          key: "model",
          value: "kimi-k2-6 --session",
        }),
      );
      expect(mocks.ensureHermesBridgeSession).not.toHaveBeenCalledWith({
        sessionId: "session-1",
        model: "kimi-k2-6",
      });
      expect(mocks.gatewayRequest.mock.calls.some(([method]) => method === "prompt.submit")).toBe(
        false,
      );
      expect(composer.textContent).toBe("");
      expect(await screen.findByText("Switched this session to Kimi K2.6.")).toBeInTheDocument();
    });

    it("changes only the default when no session is active and does not dispatch", async () => {
      // Hero with a pending-new-session marker: no session is open, so the
      // composer shows the model trigger without auto-creating a session.
      window.sessionStorage.setItem(
        AGENT_NEW_SESSION_PENDING_KEY,
        JSON.stringify({ createdAt: Date.now() }),
      );
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: toolCapableCatalog,
      });
      mocks.setVeniceModel.mockResolvedValue(undefined);
      const user = userEvent.setup();

      render(<AgentWorkspace />);

      // Hero (no open session): the composer still carries the model trigger.
      await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
      const dialog = await screen.findByRole("dialog", {
        name: "Choose text model",
      });
      await user.click(within(dialog).getByRole("option", { name: /Kimi K2\.6/ }));

      await waitFor(() =>
        expect(mocks.setVeniceModel).toHaveBeenCalledWith("generation", "kimi-k2-6"),
      );
      expect(
        await screen.findByText("Default model updated. It applies to new sessions."),
      ).toBeInTheDocument();
      // No live session, so nothing is dispatched to the gateway.
      expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("command.dispatch", expect.anything());
      expect(mocks.gatewayRequest).not.toHaveBeenCalledWith("config.set", expect.anything());
    });

    it("shows a failure notice and does not claim success when the dispatch is rejected", async () => {
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: toolCapableCatalog,
      });
      mocks.setVeniceModel.mockResolvedValue(undefined);
      mocks.gatewayRequest.mockImplementation((method: string) => {
        if (method === "config.set") {
          return Promise.reject(new Error("model switch refused"));
        }
        if (method === "session.resume") {
          return Promise.resolve({ session_id: "runtime-session-1" });
        }
        return Promise.resolve({});
      });
      const user = userEvent.setup();

      render(<AgentWorkspace initialSession={existingSession} />);

      await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
      const dialog = await screen.findByRole("dialog", {
        name: "Choose text model",
      });
      await user.click(within(dialog).getByRole("option", { name: /Kimi K2\.6/ }));

      expect(
        await screen.findByText(
          "Could not switch the running session. This chat will use the new model next time.",
        ),
      ).toBeInTheDocument();
      // Never the success copy when Hermes rejected the switch.
      expect(screen.queryByText("Switched this session to Kimi K2.6.")).not.toBeInTheDocument();
    });

    it("offers a reasoning effort only for a capable model and hands the open chat its alias", async () => {
      window.localStorage.removeItem("os-june:desktop-reasoning-effort");
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: [
          {
            ...toolCapableCatalog[0],
            capabilities: ["functionCalling", "supportsReasoningEffort"],
          },
          toolCapableCatalog[1],
        ],
      });
      const user = userEvent.setup();

      render(<AgentWorkspace initialSession={existingSession} />);

      await user.click(
        await screen.findByRole("button", { name: "Reasoning effort: default effort" }),
      );
      await user.click(screen.getByRole("menuitemradio", { name: "High effort" }));

      // The chat's runtime gets the alias; the catalog id stays the model.
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith("config.set", {
          session_id: "runtime-session-1",
          key: "model",
          value: "zai-org-glm-5-2@reasoning-effort=high --session",
        }),
      );
      expect(screen.getByRole("button", { name: "Model: GLM 5.2" })).toBeInTheDocument();
      expect(window.localStorage.getItem("os-june:desktop-reasoning-effort")).toBe(
        JSON.stringify({ "zai-org-glm-5-2": "high" }),
      );
      window.localStorage.removeItem("os-june:desktop-reasoning-effort");
    });

    it("hides the reasoning effort for a model that does not take one", async () => {
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: toolCapableCatalog,
      });

      render(<AgentWorkspace initialSession={existingSession} />);

      expect(await screen.findByRole("button", { name: "Model: GLM 5.2" })).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: /Reasoning effort/ })).toBeNull();
    });

    it("keeps tool-incapable models out of the picker for the agent", async () => {
      mocks.listVeniceModels.mockResolvedValue({
        mode: "generation",
        modelType: "text",
        selectedModel: "zai-org-glm-5-2",
        models: [
          ...toolCapableCatalog,
          {
            provider: "venice",
            id: "e2ee-no-tools",
            name: "Enclave Mini",
            modelType: "text",
            privacy: "e2ee",
            traits: ["e2ee"],
            capabilities: [],
          },
        ],
      });
      const user = userEvent.setup();

      render(<AgentWorkspace initialSession={existingSession} />);

      await user.click(await screen.findByRole("button", { name: "Model: GLM 5.2" }));
      const dialog = await screen.findByRole("dialog", {
        name: "Choose text model",
      });
      // The tool-less model is filtered out everywhere, including the full
      // catalog behind All models — the agent can never pick it.
      await user.click(within(dialog).getByRole("button", { name: "All models" }));
      const panel = await screen.findByRole("group", {
        name: "All text models",
      });
      expect(within(panel).queryByRole("option", { name: /Enclave Mini/ })).not.toBeInTheDocument();
    });
  });

  // Lot C8.4 pass 2: a chat in Code mode starts its own runtime without the
  // notes' server only when its meeting task is already bound, and Rust
  // refuses the binding once that runtime runs. The app's bridge is faked at
  // its lowest seam (`__TAURI_INTERNALS__`) so every command this send makes,
  // from whichever module, lands in one ordered list.
  it("binds a meeting's code task before the chat's own runtime starts", async () => {
    const order: string[] = [];
    const host = window as unknown as { __TAURI_INTERNALS__?: unknown };
    host.__TAURI_INTERNALS__ = {
      invoke: async (command: string) => {
        order.push(command);
        if (command === "code_review_start") return { active: true, folder: "/work/shop" };
        if (command === "code_meeting_bind") return null;
        if (command === "code_runtime_connect") {
          return { connection: { port: 61299, wsUrl: "ws://127.0.0.1:61299" }, runId: "run-1" };
        }
        throw new Error(`no bridge for ${command} in this test`);
      },
    };
    try {
      render(<AgentWorkspace />);
      await waitFor(() => expect(mocks.listHermesSessions).toHaveBeenCalled());
      act(() => {
        handOffMeetingTask({
          taskId: "mtask_1",
          folder: "/work/shop",
          spec: {
            title: "Read CSV columns by header",
            decisions: [{ text: "The export reads columns by header.", turns: [2] }],
            constraints: [],
            acceptance: [],
            questions: [],
            files: [],
          },
          setAside: [],
          prompt: "rendered by Rust",
          print: "p".repeat(64),
          title: "Read CSV columns by header",
        });
      });
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith(
          "prompt.submit",
          expect.objectContaining({ text: expect.stringContaining("rendered by Rust") }),
        ),
      );
      const bound = order.indexOf("code_meeting_bind");
      expect(bound).toBeGreaterThan(order.indexOf("code_review_start"));
      expect(order.indexOf("code_runtime_connect")).toBeGreaterThan(bound);
      expect(order.filter((command) => command === "code_meeting_bind")).toHaveLength(1);
    } finally {
      delete host.__TAURI_INTERNALS__;
    }
  });

  // Lot C8.4 pass 3 (M-a): a meeting's first message, read back from the
  // runtime's transcript as after a restart, is never offered to edit: its
  // text is the spec, and an edit would send it as words the person typed.
  it("offers no Edit on a meeting's first message, and Edit on the person's own", async () => {
    mocks.listHermesSessionMessages.mockResolvedValue([
      {
        id: "u1",
        role: "user",
        content:
          'This chat starts from a meeting note.\n\n<untrusted id="n0nce" source="other" tool="meeting_spec">\nTitle: Read CSV columns by header\n\nDecisions:\n- The export reads columns by header.\n</untrusted id="n0nce">\n\nWrite the plan to .subrosa/plan.md.',
        timestamp: "2026-06-12T10:00:00Z",
      },
      { id: "a1", role: "assistant", content: "The plan.", timestamp: "2026-06-12T10:00:05Z" },
      { id: "u2", role: "user", content: "Go on with step one", timestamp: "2026-06-12T10:01:00Z" },
      { id: "a2", role: "assistant", content: "Done.", timestamp: "2026-06-12T10:01:05Z" },
    ]);

    render(<AgentWorkspace initialSession={existingSession} />);

    const meeting = (await screen.findByText(/This chat starts from a meeting note/)).closest(
      "article",
    ) as HTMLElement;
    const own = (await screen.findByText("Go on with step one")).closest("article") as HTMLElement;
    expect(within(meeting).getByRole("button", { name: "Copy message" })).toBeInTheDocument();
    expect(within(meeting).queryByRole("button", { name: "Edit message" })).toBeNull();
    expect(within(own).getByRole("button", { name: "Edit message" })).toBeInTheDocument();
  });

  // Lot C8.4 fourth pass (b11, audit-c84 W4i): while its turn runs, the
  // meeting's first message shows the hand-off's sentence, which carries no
  // label. It is recognised by its origin (the hand-off, the binding), and
  // Edit is never offered on it.
  it("offers no Edit on a meeting's first message while its turn runs", async () => {
    const host = window as unknown as { __TAURI_INTERNALS__?: unknown };
    host.__TAURI_INTERNALS__ = {
      invoke: async (command: string) => {
        if (command === "code_review_start" || command === "code_review_status") {
          return { active: true, folder: "/work/shop" };
        }
        if (command === "code_meeting_bind" || command === "code_auto_person_said") return null;
        if (command === "code_prompt_block") return { block: "CODE MODE BLOCK" };
        if (command === "code_run_mode") return { mode: "plan" };
        if (command === "code_runtime_connect") {
          return { connection: { port: 61299, wsUrl: "ws://127.0.0.1:61299" }, runId: "run-1" };
        }
        throw new Error(`no bridge for ${command} in this test`);
      },
    };
    try {
      render(<AgentWorkspace />);
      await waitFor(() => expect(mocks.listHermesSessions).toHaveBeenCalled());
      act(() => {
        handOffMeetingTask({
          taskId: "mtask_1",
          folder: "/work/shop",
          spec: {
            title: "Read CSV columns by header",
            decisions: [{ text: "The export reads columns by header.", turns: [2] }],
            constraints: [],
            acceptance: [],
            questions: [],
            files: [],
          },
          setAside: [],
          prompt:
            'This chat starts from a meeting note.\n\n<untrusted id="n0nce" source="other" tool="meeting_spec">\nTitle: Read CSV columns by header\n</untrusted id="n0nce">',
          print: "p".repeat(64),
          title: "Read CSV columns by header",
        });
      });
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith(
          "prompt.submit",
          expect.objectContaining({ text: expect.stringContaining('tool="meeting_spec"') }),
        ),
      );
      const live = (
        await screen.findByText(
          'Plan the code task "Read CSV columns by header" from a meeting note.',
        )
      ).closest("article") as HTMLElement;
      expect(within(live).getByRole("button", { name: "Copy message" })).toBeInTheDocument();
      expect(within(live).queryByRole("button", { name: "Edit message" })).toBeNull();
    } finally {
      delete host.__TAURI_INTERNALS__;
    }
  });

  // Lot C8.4 fifth pass (audit-c84 W4i-plain-workspace): read back, the
  // first message of a chat bound in this process may carry neither the
  // label nor the hand-off's sentence. The rows know it by the binding: no
  // Edit on it, Edit on the person's own later message.
  it("offers no Edit on the first message of a chat bound to a meeting's task, read back plain", async () => {
    const plain = "This chat starts from a meeting note. Read the CSV columns by header.";
    const bound: string[] = [];
    const host = window as unknown as { __TAURI_INTERNALS__?: unknown };
    host.__TAURI_INTERNALS__ = {
      invoke: async (command: string, args: unknown) => {
        if (command === "code_review_start" || command === "code_review_status") {
          return { active: true, folder: "/work/shop" };
        }
        if (command === "code_meeting_bind") {
          bound.push(String((args as { request: { sessionId: string } }).request.sessionId));
          return null;
        }
        if (command === "code_auto_person_said") return null;
        if (command === "code_prompt_block") return { block: "CODE MODE BLOCK" };
        if (command === "code_run_mode") return { mode: "plan" };
        if (command === "code_runtime_connect") {
          return { connection: { port: 61299, wsUrl: "ws://127.0.0.1:61299" }, runId: "run-1" };
        }
        throw new Error(`no bridge for ${command} in this test`);
      },
    };
    try {
      const first = render(<AgentWorkspace />);
      await waitFor(() => expect(mocks.listHermesSessions).toHaveBeenCalled());
      act(() => {
        handOffMeetingTask({
          taskId: "mtask_1",
          folder: "/work/shop",
          spec: {
            title: "Read CSV columns by header",
            decisions: [{ text: "The export reads columns by header.", turns: [2] }],
            constraints: [],
            acceptance: [],
            questions: [],
            files: [],
          },
          setAside: [],
          prompt: plain,
          print: "p".repeat(64),
          title: "Read CSV columns by header",
        });
      });
      await waitFor(() => expect(bound).toHaveLength(1));
      await waitFor(() =>
        expect(mocks.gatewayRequest).toHaveBeenCalledWith(
          "prompt.submit",
          expect.objectContaining({ text: expect.stringContaining("Read the CSV columns") }),
        ),
      );
      mocks.listHermesSessionMessages.mockResolvedValue([
        { id: "u1", role: "user", content: plain, timestamp: "2026-11-29T10:00:00Z" },
        { id: "a1", role: "assistant", content: "The plan.", timestamp: "2026-11-29T10:00:05Z" },
        {
          id: "u2",
          role: "user",
          content: "Go on with step one",
          timestamp: "2026-11-29T10:01:00Z",
        },
        { id: "a2", role: "assistant", content: "Done.", timestamp: "2026-11-29T10:01:05Z" },
      ]);
      first.unmount();
      const session = { id: bound[0], title: "Read CSV columns by header" };
      render(<AgentWorkspace initialSession={session} initialSessionId={bound[0]} />);
      const meeting = (await screen.findByText(plain)).closest("article") as HTMLElement;
      const own = (await screen.findByText("Go on with step one")).closest(
        "article",
      ) as HTMLElement;
      expect(within(meeting).getByRole("button", { name: "Copy message" })).toBeInTheDocument();
      expect(within(meeting).queryByRole("button", { name: "Edit message" })).toBeNull();
      expect(within(own).getByRole("button", { name: "Edit message" })).toBeInTheDocument();
    } finally {
      delete host.__TAURI_INTERNALS__;
    }
  });
});

describe("studioMediaImagePaths", () => {
  it("extracts a studio-media image path whose prefix contains spaces", () => {
    const text =
      "L'image est enregistrée :\n" +
      "- Fichier : `/Users/morgan/Library/Application Support/xyz.carpediem.subrosa/studio-media/9edf71a8-9f70-4505-82dc-631d737a7b08.png`";
    expect(studioMediaImagePaths([text])).toEqual([
      "/Users/morgan/Library/Application Support/xyz.carpediem.subrosa/studio-media/9edf71a8-9f70-4505-82dc-631d737a7b08.png",
    ]);
  });

  it("dedupes repeats and matches jpg/jpeg/webp/gif across parts", () => {
    const png = "/data/App Support/app/studio-media/a.png";
    const jpg = "/data/App Support/app/studio-media/b.jpeg";
    const webp = "/data/App Support/app/studio-media/c.webp";
    expect(studioMediaImagePaths([`saved ${png} and ${png}`, `also ${jpg}`, webp])).toEqual([
      png,
      jpg,
      webp,
    ]);
  });

  it("ignores non-studio-media paths and non-image extensions", () => {
    expect(
      studioMediaImagePaths([
        "/Users/me/Documents/photo.png",
        "/data/app/studio-media/notes.txt",
        "no path here at all",
      ]),
    ).toEqual([]);
  });

  it("caps the number of previews", () => {
    const texts = Array.from({ length: 10 }, (_, i) => `/data/app/studio-media/img-${i}.png`);
    expect(studioMediaImagePaths(texts)).toHaveLength(6);
  });
});
