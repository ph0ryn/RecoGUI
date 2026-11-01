import { describe, expect, it } from "vite-plus/test";

import { demoGateway } from "./demoGateway";

describe("demo history queries", () => {
  it("finds transcript text even when the title does not contain the term", async () => {
    const page = await demoGateway.searchHistory({ query: "アクセシビリティ" });

    expect(page.items.map(({ id }) => id)).toEqual(["session-1"]);
  });

  it("applies filters, global sort and pagination as one query", async () => {
    const query = { limit: 1, sort: "longest" as const, status: "completed" as const };
    const first = await demoGateway.listHistory(query);

    expect(first.items.map(({ id }) => id)).toEqual(["session-1"]);
    expect(first.nextCursor).toBeDefined();
    const next = await demoGateway.listHistory({ ...query, cursor: first.nextCursor });

    expect(next.items.map(({ id }) => id)).toEqual(["session-2"]);
    expect(next.nextCursor).toBeUndefined();
    const files = await demoGateway.listHistory({ ...query, inputKind: "file" });

    expect(files.items.map(({ id }) => id)).toEqual(["session-1"]);
    expect(files.nextCursor).toBeUndefined();
  });

  it("returns no demo rows for a query without a match", async () => {
    await expect(demoGateway.listHistory({ query: "no-such-transcript" })).resolves.toEqual({
      items: [],
    });
  });
});
