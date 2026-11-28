// The DOM side of the right-click menu, shared by App.svelte and Modal.svelte:
// finding text fields and selected text, suppressing the webview's own menu,
// the keyboard trigger and the text actions.

import * as api from "./api";
import type { MenuTarget } from "./menus";

export type TextField = HTMLInputElement | HTMLTextAreaElement;

/** Input types that hold text and support the selection API. */
const TEXT_TYPES: Record<string, true> = { "": true, text: true, search: true, url: true, tel: true, password: true };

/** The text field that is, or contains, `element`; null for a button, check box or other input. */
export function textFieldOf(element: Element | null): TextField | null {
  const field = element?.closest("input, textarea");
  if (field instanceof HTMLTextAreaElement) return field;
  if (field instanceof HTMLInputElement && field.type in TEXT_TYPES) return field;
  return null;
}

/** What a text menu acts on: a field, or `text` selected in the page. */
export interface TextMenu {
  target: MenuTarget;
  field: TextField | null;
  /** The selected page text; empty for a field. */
  text: string;
}

/** The text menu for a click on `element`: its field, or the page selection when `element` lies in it; else null. */
export function textMenuAt(element: Element | null): TextMenu | null {
  const field = textFieldOf(element);
  if (field !== null) {
    const target: MenuTarget = {
      kind: "text",
      hasSelection: field.selectionStart !== field.selectionEnd,
      editable: !field.readOnly && !field.disabled,
    };
    return { target, field, text: "" };
  }
  const selection = window.getSelection();
  const text = selection?.toString() ?? "";
  if (element !== null && selection !== null && text !== "" && selection.containsNode(element, true)) {
    return { target: { kind: "selection" }, field: null, text };
  }
  return null;
}

/**
 * Cancels the webview's own menu for a right-click. Returns false when the event is
 * left alone: in a dev build, Shift+right-click keeps Inspect reachable.
 */
export function suppressNativeMenu(event: MouseEvent): boolean {
  if (import.meta.env.DEV && event.shiftKey) return false;
  event.preventDefault();
  return true;
}

/** Whether a key press asks for the menu of the focused element: the Menu key or Shift+F10. */
export function isMenuKey(event: KeyboardEvent): boolean {
  return event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey);
}

/** The bottom-left corner of `element`, where a keyboard-opened menu appears. */
export function cornerOf(element: Element): { x: number; y: number } {
  const box = element.getBoundingClientRect();
  return { x: box.left, y: box.bottom };
}

/**
 * Runs a text menu item. Cut and Copy go through the app's clipboard command; Paste
 * inserts at the selection and fires `paste` then `input`, so a field that treats a
 * paste specially (the add dialog's links box parses at once) sees one.
 */
export async function runTextAction(id: string, field: TextField | null, text: string): Promise<void> {
  if (field === null) {
    if (id === "copy") await api.copyText(text);
    return;
  }
  const start = field.selectionStart ?? 0;
  const end = field.selectionEnd ?? 0;
  const input = () => field.dispatchEvent(new Event("input", { bubbles: true }));
  switch (id) {
    case "copy":
      await api.copyText(field.value.slice(start, end));
      break;
    case "cut":
      await api.copyText(field.value.slice(start, end));
      field.setRangeText("", start, end, "end");
      input();
      break;
    case "paste": {
      const clip = await api.readClipboard();
      field.dispatchEvent(new Event("paste", { bubbles: true }));
      field.setRangeText(clip, start, end, "end");
      input();
      break;
    }
    case "select-all":
      field.select();
      break;
  }
}
