// Closing a window by a click on the backdrop behind it.
//
// A click is reported to the common parent of where the button went down and where it
// came up. Selecting text in a field and letting go outside the window therefore looks
// like a click on the backdrop, and used to close the window with everything typed.
// So both ends have to be on the backdrop itself.
export function backdropClose(node: HTMLElement, close: () => void) {
  let pressed = false;
  const down = (e: MouseEvent) => { pressed = e.target === node; };
  const click = (e: MouseEvent) => {
    if (pressed && e.target === node) close();
    pressed = false;
  };
  node.addEventListener("mousedown", down);
  node.addEventListener("click", click);
  return {
    update(next: () => void) { close = next; },
    destroy() {
      node.removeEventListener("mousedown", down);
      node.removeEventListener("click", click);
    },
  };
}
