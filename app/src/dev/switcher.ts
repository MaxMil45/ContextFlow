// The switcher with sample data in an ordinary browser: `npm run dev`, then
// open http://localhost:1420/src/dev/switcher.html in a window of 780 by 400.
// Development only: vite.config.ts builds the real pages and not this one.

import { installMockBackend } from "./mockBackend";

const page = new DOMParser().parseFromString(await (await fetch("/switcher.html")).text(), "text/html");
document.body.prepend(page.getElementById("panel")!);
installMockBackend();
await import("../switcher");
export {};
