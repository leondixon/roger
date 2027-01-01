export type Child = Node | string | null | undefined | false;

export interface ElementOptions {
  className?: string;
  id?: string;
  text?: string;
  attrs?: Record<string, string | null | undefined>;
  dataset?: Record<string, string>;
  on?: Partial<{
    [K in keyof HTMLElementEventMap]: (event: HTMLElementEventMap[K]) => void;
  }>;
}

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  options?: ElementOptions | null,
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (options) {
    if (options.className !== undefined) node.className = options.className;
    if (options.id !== undefined) node.id = options.id;
    if (options.text !== undefined) node.textContent = options.text;
    if (options.attrs) {
      for (const [name, value] of Object.entries(options.attrs)) {
        if (value !== null && value !== undefined) {
          node.setAttribute(name, value);
        }
      }
    }
    if (options.dataset) {
      for (const [key, value] of Object.entries(options.dataset)) {
        node.dataset[key] = value;
      }
    }
    if (options.on) {
      for (const [event, handler] of Object.entries(options.on)) {
        if (handler) {
          node.addEventListener(event, handler as EventListener);
        }
      }
    }
  }
  appendChildren(node, children);
  return node;
}

export function appendChildren(parent: Node, children: Child[]): void {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    parent.appendChild(typeof child === "string" ? document.createTextNode(child) : child);
  }
}

export function setChildren(parent: Element, children: Child[]): void {
  parent.replaceChildren();
  appendChildren(parent, children);
}
