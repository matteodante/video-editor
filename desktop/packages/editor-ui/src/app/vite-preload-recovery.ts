interface RecoverDevVitePreloadOptions {
  save: () => Promise<boolean>
  reload: () => void
  onSaveFailure: () => void | Promise<void>
}

export async function recoverDevVitePreload({
  save,
  reload,
  onSaveFailure,
}: RecoverDevVitePreloadOptions): Promise<boolean> {
  if (!(await save())) {
    await onSaveFailure()
    return false
  }

  reload()
  return true
}
