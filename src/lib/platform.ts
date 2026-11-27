// The system the webview runs on. Wine and Proton exist on Linux only; the
// webview exposes the system in its user agent.

/** Whether the app runs on Linux. */
export const onLinux: boolean = navigator.userAgent.includes("Linux");

/** Whether the app runs on macOS, where the command key replaces Ctrl. */
export const onMac: boolean = navigator.userAgent.includes("Mac");
