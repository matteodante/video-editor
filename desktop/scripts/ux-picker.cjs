const fs = require('node:fs')

module.exports = (dialog, file) => {
  dialog.showOpenDialog = async () => {
    if (!fs.existsSync(file)) return { canceled: true, filePaths: [] }
    const filePaths = JSON.parse(fs.readFileSync(file, 'utf8'))
    fs.unlinkSync(file)
    return { canceled: !filePaths.length, filePaths }
  }
}
