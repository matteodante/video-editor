import { mountEditor } from '@editor/ui'

function StandaloneLicenseNotices() {
  return (
    <section className="space-y-4">
      <h2 className="text-xl font-semibold">Core Engine &amp; Native Components</h2>
      <p className="text-sm text-muted-foreground">
        Copyright (C) 2026 Matteo Dante. Video Editor is dual-licensed under the GNU Affero General Public License
        v3.0 or later (<code className="rounded bg-muted px-1 py-0.5 font-mono text-xs">LICENSE</code>) or a commercial
        license (<code className="rounded bg-muted px-1 py-0.5 font-mono text-xs">LICENSE-COMMERCIAL.md</code>).
        Attribution requirements live in{' '}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs">NOTICE</code>.
      </p>
      <ul className="divide-y divide-border rounded-lg border border-border bg-card text-sm">
        <li className="flex flex-col gap-1 p-4 sm:flex-row sm:items-baseline sm:justify-between">
          <div>
            <p className="font-medium">Video Editor Core</p>
            <p className="text-xs text-muted-foreground">
              Rust engine, wgpu compositor, N-API addon, CLI, and Electron shell (
              <code className="font-mono">LICENSE</code> &amp; <code className="font-mono">LICENSE-COMMERCIAL.md</code>)
            </p>
          </div>
          <span className="self-start rounded bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
            AGPL-3.0-or-later
          </span>
        </li>
        <li className="flex flex-col gap-1 p-4 sm:flex-row sm:items-baseline sm:justify-between">
          <div>
            <p className="font-medium">FFmpeg Shared Libraries</p>
            <p className="text-xs text-muted-foreground">
              LGPL shared libraries shipped alongside notices in{' '}
              <code className="font-mono">ffmpeg/COPYING.LGPLv2.1</code> &amp;{' '}
              <code className="font-mono">THIRD_PARTY_NOTICES.md</code>
            </p>
          </div>
          <span className="self-start rounded bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
            LGPL-2.1-or-later
          </span>
        </li>
      </ul>
    </section>
  )
}

// Standalone desktop video editor shell (AGPL-3.0-or-later / Commercial).
mountEditor({
  brand: {
    extraLicenseNotices: StandaloneLicenseNotices,
  },
})
