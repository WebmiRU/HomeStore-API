// Runs in Chromium against the rendered control, including its current state.
element => {
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 1
  const context = canvas.getContext('2d', { willReadFrequently: true })
  function rgba(value) {
    context.clearRect(0, 0, 1, 1)
    context.fillStyle = value
    context.fillRect(0, 0, 1, 1)
    return [...context.getImageData(0, 0, 1, 1).data].map(channel => channel / 255)
  }
  function over(front, back) {
    return front.slice(0, 3).map((channel, i) => channel * front[3] + back[i] * (1 - front[3])).concat(1)
  }
  function luminance(rgb) {
    const linear = rgb.slice(0, 3).map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
    return linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722
  }
  const ancestors = []
  for (let node = element; node; node = node.parentElement) ancestors.unshift(node)
  let background = [1, 1, 1, 1]
  for (const node of ancestors) background = over(rgba(getComputedStyle(node).backgroundColor), background)
  const style = getComputedStyle(element)
  const foreground = over(rgba(style.color), background)
  const a = luminance(foreground), b = luminance(background)
  return {
    contrast: (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05),
    text: element.innerText.trim(),
    color: style.color,
    background: style.backgroundColor,
    focusVisible: element.matches(':focus-visible'),
    outline: style.outlineStyle,
    outlineWidth: parseFloat(style.outlineWidth),
  }
}
