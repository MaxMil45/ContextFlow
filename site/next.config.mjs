// Static export: Vercel (or any static host) serves the files in `out/`.
const nextConfig = {
  output: "export",
  images: { unoptimized: true },
};

export default nextConfig;
