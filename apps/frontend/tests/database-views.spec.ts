import { describe, it, expect } from "bun:test";
import { createTableViewState, defaultGroupBy, defaultViewName, tagTextColor, visibleProperties } from "../src/lib/database/views/table";
import type { DbProperty } from "@leyra/shared";

const props: DbProperty[] = [
  { id: "t", name: "Notes", type: "text", config: {} },
  { id: "s", name: "Status", type: "select", config: { options: [] } },
  { id: "c", name: "Done", type: "checkbox", config: {} }
];

describe("database views", () => {
  it("creates table view state", () => {
    expect(createTableViewState({ viewId: "view-1" }).viewId).toBe("view-1");
  });

  it("orders visible properties from the view config", () => {
    expect(visibleProperties(props).map((p) => p.id)).toEqual(["t", "s", "c"]);
    expect(visibleProperties(props, { visibleProperties: ["c", "t", "gone"] }).map((p) => p.id)).toEqual(["c", "t"]);
  });

  it("picks a board grouping property", () => {
    expect(defaultGroupBy(props)?.id).toBe("s");
    expect(defaultGroupBy(props, { groupBy: "Done" })?.id).toBe("c");
    expect(defaultGroupBy([props[0]])).toBeUndefined();
  });

  it("names new views uniquely and picks readable tag colors", () => {
    expect(defaultViewName("board", ["Table", "Board"])).toBe("Board 2");
    expect(tagTextColor("#16a34a")).toBe("#ffffff");
    expect(tagTextColor("#fdecc8")).toBe("#37352f");
    expect(tagTextColor(undefined)).toBe("inherit");
  });
});
