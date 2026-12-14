export type ChangelogGroup = 'added' | 'fixed' | 'improved'

type ChangelogItem = {
  title: string
}

type ChangelogSubtitle = 'initialRelease'

export type ChangelogEntry = {
  version: string
  date: string
  subtitleKey?: ChangelogSubtitle
  groups: Partial<Record<ChangelogGroup, ChangelogItem[]>>
}

export type ChangelogFile = {
  current: ChangelogEntry | null
  releases: ChangelogEntry[]
}
