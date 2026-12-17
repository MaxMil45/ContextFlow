import { fileURLToPath } from "node:url";

// Static export: Vercel (or any static host) serves the files in `out/`.
const nextConfig = {
  output: "export",
  images: { unoptimized: true },
  // Pin the project root to this folder so a stray lockfile higher up the
  // disk (e.g. in the user's home folder) is never picked as the root.
  turbopack: { root: fileURLToPath(new URL(".", import.meta.url)) },
};

export default nextConfig;
