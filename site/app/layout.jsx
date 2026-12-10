import { Instrument_Serif, IBM_Plex_Sans, IBM_Plex_Mono } from "next/font/google";
import "./globals.css";

const serif = Instrument_Serif({ subsets: ["latin"], weight: "400", style: ["normal", "italic"], variable: "--font-serif" });
const sans = IBM_Plex_Sans({ subsets: ["latin"], weight: ["400", "500", "600"], variable: "--font-sans" });
const mono = IBM_Plex_Mono({ subsets: ["latin"], weight: ["400", "500"], variable: "--font-mono" });

export const metadata = {
  metadataBase: new URL("https://contextflow-site.vercel.app"),
  title: "ContextFlow · Never lose project context again",
  description:
    "ContextFlow saves the apps, windows, browser tabs and folders of each piece of work on Windows, and brings them back exactly where they were, with a note on where you left off.",
  icons: { icon: "/assets/icon.png" },
  openGraph: { images: ["/assets/app.png"] },
};

export default function RootLayout({ children }) {
  return (
    <html lang="en" className={`${serif.variable} ${sans.variable} ${mono.variable}`}>
      <body>{children}</body>
    </html>
  );
}
