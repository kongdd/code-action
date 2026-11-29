export function createMenuHoverGuard() {
  let pointer: [number, number] | null = null;
  let closedAt: [number, number] | null = null;

  return {
    track(event: Pick<MouseEvent, "screenX" | "screenY">) {
      pointer = [event.screenX, event.screenY];
      if (closedAt && (pointer[0] !== closedAt[0] || pointer[1] !== closedAt[1])) {
        closedAt = null;
      }
    },
    close() { closedAt = pointer; },
    get blocked() { return closedAt !== null; },
  };
}
