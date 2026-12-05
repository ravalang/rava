import type { Metadata, Viewport } from "next"
import type { ReactNode } from "react"
import { Geist, Geist_Mono } from "next/font/google"
import { SiteHeader } from "@/components/site/SiteHeader"
import "./globals.css"

const geistSans = Geist({
  variable: "--font-geist-sans",
  subsets: ["latin"],
})

const geistMono = Geist_Mono({
  variable: "--font-geist-mono",
  subsets: ["latin"],
})

export const metadata: Metadata = {
  title: {
    default: "Rava Documentation",
    template: "%s · Rava Documentation",
  },
  description:
    "Official documentation for Rava, a general-purpose statically typed language with native ahead-of-time compilation.",
  applicationName: "Rava Documentation",
  keywords: ["Rava", "programming language", "language documentation", "native AOT", "static typing"],
  category: "technology",
}

export const viewport: Viewport = {
  colorScheme: "light dark",
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#f7f9fb" },
    { media: "(prefers-color-scheme: dark)", color: "#070b10" },
  ],
}

const themeScript = `
(() => {
  try {
    const stored = localStorage.getItem("rava-docs-theme");
    const dark = stored ? stored === "dark" : window.matchMedia("(prefers-color-scheme: dark)").matches;
    document.documentElement.classList.toggle("dark", dark);
  } catch {}
})();
`

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html
      lang="en"
      suppressHydrationWarning
      className={`${geistSans.variable} ${geistMono.variable} h-full antialiased`}
    >
      <head>
        <script dangerouslySetInnerHTML={{ __html: themeScript }} />
      </head>
      <body className="min-h-full">
        <SiteHeader />
        {children}
      </body>
    </html>
  )
}
