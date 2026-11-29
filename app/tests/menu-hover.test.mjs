import { strict as assert } from "node:assert";
import { test } from "node:test";
import { createMenuHoverGuard } from "../src/menu-hover.ts";

const pointer = (screenX, screenY) => ({ screenX, screenY });

test("menu close ignores stationary hover until the pointer moves", () => {
  const guard = createMenuHoverGuard();
  guard.track(pointer(10, 20));
  guard.close();
  assert.equal(guard.blocked, true);

  guard.track(pointer(10, 20));
  assert.equal(guard.blocked, true);
  guard.track(pointer(10, 21));
  assert.equal(guard.blocked, false);
});

test("each menu close uses the latest pointer position", () => {
  const guard = createMenuHoverGuard();
  guard.close();
  assert.equal(guard.blocked, false);

  guard.track(pointer(10, 20));
  guard.track(pointer(30, 40));
  guard.close();
  guard.track(pointer(30, 40));
  assert.equal(guard.blocked, true);
  guard.track(pointer(10, 20));
  assert.equal(guard.blocked, false);
});
