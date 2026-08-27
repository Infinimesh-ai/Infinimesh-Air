import { afterEach, describe, expect, it, vi } from "vitest";
import {
  addWorkspace,
  createWorkspace,
  fetchWorkspaces,
  isWorkspaceStore,
  removeWorkspace,
} from "../src/workspaces";

afterEach(() => vi.unstubAllGlobals());

describe("Workspace API", () => {
  it("accepts only absolute local Workspace metadata", () => {
    expect(isWorkspaceStore({
      schema: 1,
      workspaces: [{ path: "/home/user/Air Workspaces/demo", added_at: "2026-08-25T00:00:00Z" }],
    })).toBe(true);
    expect(isWorkspaceStore({
      schema: 1,
      workspaces: [{ path: "../escape", added_at: "2026-08-25T00:00:00Z" }],
    })).toBe(false);
  });

  it("sends a Workspace name without filesystem authority", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({
      path: "/home/user/Air Workspaces/demo",
      added_at: "2026-08-25T00:00:00Z",
    }), { status: 200, headers: { "content-type": "application/json" } }));
    vi.stubGlobal("fetch", fetchMock);
    await createWorkspace("demo");
    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toEqual({ name: "demo" });
  });

  it("adds and revokes the exact local path without requesting file deletion", async () => {
    const workspace = {
      path: "/home/user/projects/demo",
      added_at: "2026-08-25T00:00:00Z",
    };
    const fetchMock = vi.fn().mockImplementation(async () => new Response(JSON.stringify(workspace), {
      status: 200,
      headers: { "content-type": "application/json" },
    }));
    vi.stubGlobal("fetch", fetchMock);

    await addWorkspace(workspace.path);
    await removeWorkspace(workspace.path);

    expect(fetchMock.mock.calls[0][0]).toBe("/api/air/workspaces/add");
    expect(JSON.parse(String(fetchMock.mock.calls[0][1].body))).toEqual({ path: workspace.path });
    expect(fetchMock.mock.calls[1][0]).toBe("/api/air/workspaces");
    expect(fetchMock.mock.calls[1][1].method).toBe("DELETE");
    expect(JSON.parse(String(fetchMock.mock.calls[1][1].body))).toEqual({ path: workspace.path });
  });

  it("reports malformed backend lists", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("{}", { status: 200 })));
    await expect(fetchWorkspaces()).rejects.toThrow("无法识别的 Workspace 列表");
  });
});
