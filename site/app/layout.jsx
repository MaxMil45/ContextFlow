import { Newsreader, IBM_Plex_Sans, IBM_Plex_Mono } from "next/font/google";
import "./globals.css";

const serif = Newsreader({
  subsets: ["latin"],
  weight: ["400", "500"],
  style: ["normal", "italic"],
  variable: "--font-serif",
});
const sans = IBM_Plex_Sans({
  subsets: ["latin"],
  weight: ["400", "500", "600"],
  variable: "--font-sans",
});
const mono = IBM_Plex_Mono({
  subsets: ["latin"],
  weight: ["400", "500"],
  variable: "--font-mono",
});

export const metadata = {
  metadataBase: new URL("https://contextflow-site.vercel.app"),
  title: "ContextFlow · Never lose project context again",
  description:
    "ContextFlow saves the apps, windows, browser tabs and folders of each piece of work on Windows, and brings them back exactly where they were, with a note on where you left off.",
  icons: { icon: "/assets/icon.png" },
  openGraph: {
    type: "website",
    siteName: "ContextFlow",
    title: "ContextFlow · Never lose project context again",
    description:
      "Press one key and your whole Windows desk changes: apps, windows, browser tabs and folders come back where they were.",
    images: ["/assets/app.png"],
  },
  twitter: { card: "summary_large_image", images: ["/assets/app.png"] },
};

export const viewport = {
  themeColor: [
    { media: "(prefers-color-scheme: dark)", color: "#111216" },
    { media: "(prefers-color-scheme: light)", color: "#f4f2ec" },
  ],
};

// Runs before paint: a saved choice wins, otherwise follow the OS setting.
const themeScript = `(function(){var d=document.documentElement,t=null;try{t=localStorage.getItem('cf-theme');}catch(e){}if(t!=='light'&&t!=='dark'){t=window.matchMedia&&window.matchMedia('(prefers-color-scheme: light)').matches?'light':'dark';}d.dataset.theme=t;})();`;

export default function RootLayout({ children }) {
  return (
    <html
      lang="en"
      data-theme="dark"
      suppressHydrationWarning
      className={`${serif.variable} ${sans.variable} ${mono.variable}`}
    >
      <head>
        <script dangerouslySetInnerHTML={{ __html: themeScript }} />
      </head>
      <body>{children}</body>
    </html>
  );
}
