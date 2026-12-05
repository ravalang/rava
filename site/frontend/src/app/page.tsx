import Link from "next/link"
import { ArrowRight, BookOpenText, Download, FileCode2, LayoutGrid } from "lucide-react"
import { TerminalBlock } from "@/components/docs/CodeBlock"
import { SceneParts, SceneView } from "@/components/scenes/SceneView"
import { InlineText } from "@/components/site/InlineText"
import { SiteFooter } from "@/components/site/SiteFooter"
import { CURRENT_DOCS_VERSION, docsHref } from "@/lib/docs-data"
import { MANIFESTO } from "@/lib/manifesto"
import { HOME_SCENES, SCENE_RELEASE } from "@/lib/scenes"

const release = CURRENT_DOCS_VERSION.label
const archive = `rava-${release}-aarch64-apple-darwin`

const installCommand = [
  `curl -LO https://github.com/ravalang/rava/releases/download/v${release}/${archive}.tar.gz`,
  `tar -xzf ${archive}.tar.gz`,
  `export PATH="$PWD/${archive}/bin:$PATH"`,
  "rava --version",
].join("\n")

const waysIn = [
  {
    icon: BookOpenText,
    title: "Why Rava",
    description: "The ideas behind the language, each one followed by a program that shows it.",
    href: "/why",
  },
  {
    icon: LayoutGrid,
    title: "Rava at a glance",
    description: "Fifteen short programs grouped by what they show, each with Rava's answer.",
    href: "/glance",
  },
  {
    icon: Download,
    title: "Install",
    description: "Download the release or build Rava from source, then check and run a first program.",
    href: docsHref("getting-started/install"),
  },
  {
    icon: FileCode2,
    title: "Reference",
    description: "The specification, the standard library and the grammar of Rava 0.0.3.",
    href: docsHref("reference/specification"),
  },
]

const appPoints = [
  "The policy is written as rules, and when one does not hold, the refusal people see is Rava's own explanation.",
  "Money stays exact from the form to the payment, and every answer is canonical JSON you can watch on the wire.",
  "`rava plan` lists everything the server may touch, and nothing in that list lets it reach the network.",
]

export default async function Home() {
  const [first, ...rest] = HOME_SCENES

  return (
    <main className="home-shell">
      <section className="home-hero">
        <div className="home-hero-glow" aria-hidden="true" />

        <div className="home-hero-inner">
          <div className="home-hero-copy">
            <div className="home-kicker">
              <span className="home-kicker-dot" />
              Rava {release}
            </div>

            <h1>{MANIFESTO.title}</h1>

            <p className="home-hero-lead">
              <em>{MANIFESTO.sentence}</em>
            </p>

            <div className="home-hero-actions">
              <Link href={docsHref("getting-started/install")} className="button-primary">
                Install Rava
                <ArrowRight className="size-4" />
              </Link>
              <Link href="/why" className="button-secondary">
                Why Rava
              </Link>
            </div>
          </div>

          <div className="home-hero-visual">
            <div className="hero-scene">
              <p className="hero-scene-meaning">
                <em>{first.meaning}</em>
              </p>
              <SceneParts scene={first} className="hero-scene-parts" frameClassName="home-code scene-frame" />
              <p className="hero-scene-note">
                <InlineText text={first.note} />
              </p>
            </div>
          </div>
        </div>
      </section>

      <section className="home-scenes" aria-labelledby="home-scenes-heading">
        <div className="home-section-heading">
          <span>Rava at a glance</span>
          <h2 id="home-scenes-heading">What you mean, what you write and what Rava says</h2>
        </div>

        <div className="scene-list">
          {rest.map((scene) => (
            <SceneView key={scene.id} scene={scene} />
          ))}
        </div>

        <div className="home-scenes-close">
          <p>Every program on this site ran on Rava {SCENE_RELEASE}.</p>
          <Link href="/glance" className="text-link">
            More examples
            <ArrowRight className="size-4" />
          </Link>
        </div>
      </section>

      <section className="home-app" aria-labelledby="home-app-heading">
        <div className="home-app-copy">
          <div className="home-section-heading">
            <span>A real application</span>
            <h2 id="home-app-heading">Expense Desk</h2>
            <p>
              People file their expenses each month with receipts, managers approve what the policy
              sends them, and finance pays the reports that are complete. It is about 4,000 lines of
              Rava with a Basis UI interface, and it runs on your own machine.
            </p>
          </div>
          <ul className="home-app-points">
            {appPoints.map((point) => (
              <li key={point}>
                <InlineText text={point} />
              </li>
            ))}
          </ul>
          <div className="home-app-links">
            <a href="https://github.com/ravalang/expense-desk" className="text-link">
              Expense Desk on GitHub
              <ArrowRight className="size-4" />
            </a>
            <Link href={docsHref("think/start-from-the-words")} className="text-link">
              The policy it grew from, in Think in Rava
              <ArrowRight className="size-4" />
            </Link>
          </div>
        </div>
        <figure className="home-app-shot">
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            className="dark:hidden"
            src="/expense-desk/approvals-light.png"
            alt="Expense Desk's approvals screen, with the raw JSON of each request and answer shown beside it"
            width={2880}
            height={1800}
            loading="lazy"
          />
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            className="hidden dark:block"
            src="/expense-desk/approvals-dark.png"
            alt="Expense Desk's approvals screen, with the raw JSON of each request and answer shown beside it"
            width={2880}
            height={1800}
            loading="lazy"
          />
        </figure>
      </section>

      <section className="home-install" aria-labelledby="home-install-heading">
        <div className="home-section-heading">
          <span>Install</span>
          <h2 id="home-install-heading">Install Rava {release}</h2>
          <p>The release runs on macOS with Apple silicon, and builds for Linux come next.</p>
        </div>
        <div className="home-install-command">
          <TerminalBlock code={installCommand} />
          <Link href={docsHref("getting-started/install")} className="text-link">
            Verify the download, or build Rava from source
            <ArrowRight className="size-4" />
          </Link>
        </div>
      </section>

      <section className="home-paths" aria-labelledby="home-paths-heading">
        <div className="home-paths-inner">
          <div className="home-section-heading home-section-heading-light">
            <span>Ways in</span>
            <h2 id="home-paths-heading">Where to go from here</h2>
          </div>

          <div className="home-path-grid home-path-grid-four">
            {waysIn.map(({ icon: Icon, title, description, href }) => (
              <Link key={title} href={href} className="home-path-card">
                <div className="home-path-top">
                  <Icon className="size-5" />
                </div>
                <h3>{title}</h3>
                <p>{description}</p>
              </Link>
            ))}
          </div>

          <p className="home-paths-next">
            <Link href={docsHref("think/start-from-the-words")}>Think in Rava</Link> follows one
            expense policy from its first words to a checked program, and{" "}
            <Link href={docsHref("tour/first-project")}>the tour</Link> takes a programmer through
            Rava page by page, from a first project to services and model answers.
          </p>
        </div>
      </section>

      <section className="home-why" aria-labelledby="home-why-heading">
        <div className="home-section-heading">
          <span id="home-why-heading">Why Rava</span>
        </div>
        <p className="home-why-text">
          <InlineText text={MANIFESTO.paragraphs[0]} />
        </p>
        <Link href="/why" className="text-link">
          Read the whole text
          <ArrowRight className="size-4" />
        </Link>
      </section>

      <SiteFooter />
    </main>
  )
}
