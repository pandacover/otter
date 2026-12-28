export const editors = [
  {value:'notepad',label:'Notepad'},
  {value:'vscode',label:'VS Code'},
  {value:'cursor',label:'Cursor'},
  {value:'zed',label:'Zed'},
]

const key = 'zero.trustedEditor'
function preferred() {
  try { return editors.find(item => item.value === localStorage.getItem(key)) ?? editors[0] }
  catch { return editors[0] }
}

export const editor = $state({ current: preferred() })
export function chooseEditor(value: string) {
  editor.current = editors.find(item => item.value === value) ?? editors[0]
  localStorage.setItem(key, editor.current.value)
}
