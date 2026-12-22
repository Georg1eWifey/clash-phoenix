import { readFileSync } from 'node:fs'

async function sendTelegramNotification() {
  for (const name of [
    'TELEGRAM_BOT_TOKEN',
    'TELEGRAM_CHAT_ID',
    'GITHUB_REPOSITORY',
    'VERSION',
  ]) {
    if (!process.env[name]) throw new Error(`${name} is required`)
  }
  const version = process.env.VERSION
  const chatId = process.env.TELEGRAM_CHAT_ID
  const releasesUrl = `https://github.com/${process.env.GITHUB_REPOSITORY}/releases/tag`

  const isAutobuild =
    process.env.BUILD_TYPE === 'autobuild' || version.includes('autobuild')
  const buildType = isAutobuild ? '滚动更新版' : '正式版'

  console.log(`Preparing Telegram notification for ${buildType} ${version}`)
  console.log(`Target channel: ${chatId}`)

  let releaseContent
  try {
    releaseContent = readFileSync('release.txt', 'utf-8')
    console.log('成功读取 release.txt 文件')
  } catch (error) {
    console.error('无法读取 release.txt，使用默认发布说明', error)
    releaseContent = '更多新功能现已支持，详细更新日志请查看发布页面。'
  }

  function convertMarkdownToTelegramHTML(content) {
    // Strip stray HTML tags and markdown bold from heading text
    const cleanHeading = (text) =>
      text
        .replace(/<\/?[^>]+>/g, '')
        .replace(/\*\*/g, '')
        .trim()
    return content
      .split(/\r?\n/)
      .map((line) => {
        if (line.trim().length === 0) {
          return ''
        } else if (line.startsWith('## ')) {
          return `<b>${cleanHeading(line.replace('## ', ''))}</b>`
        } else if (line.startsWith('### ')) {
          return `<b>${cleanHeading(line.replace('### ', ''))}</b>`
        } else if (line.startsWith('#### ')) {
          return `<b>${cleanHeading(line.replace('#### ', ''))}</b>`
        } else {
          let processedLine = line.replace(
            /\[([^\]]+)\]\(([^)]+)\)/g,
            (match, text, url) => {
              const encodedUrl = encodeURI(url)
              return `<a href="${encodedUrl}">${text}</a>`
            },
          )
          processedLine = processedLine.replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>')
          return processedLine
        }
      })
      .join('\n')
  }

  function normalizeDetailsTags(content) {
    return content
      .replace(/<!--[\s\S]*?-->/g, '')
      .replace(
        /<summary>\s*<strong>\s*(.*?)\s*<\/strong>\s*<\/summary>/g,
        '\n<b>$1</b>\n',
      )
      .replace(/<summary>\s*(.*?)\s*<\/summary>/g, '\n<b>$1</b>\n')
      .replace(/<\/?details>/g, '')
      .replace(/<\/?strong>/g, (m) => (m === '</strong>' ? '</b>' : '<b>'))
      .replace(/<br\s*\/?>/g, '\n')
  }

  function sanitizeTelegramHTML(content) {
    const allowedTag =
      /^<\/?(?:b|strong|i|em|u|ins|s|strike|del|a|code|pre|blockquote|tg-spoiler|tg-emoji)(?:\s[^<>]*)?>$/i
    // Match tags or lone brackets separately so stray changelog text cannot swallow a real tag.
    return content
      .replace(/<\/?[a-z][^<>]*>|[<>]/gi, (token) => {
        if (token === '<') return '&lt;'
        if (token === '>') return '&gt;'
        return allowedTag.test(token)
          ? token
          : token.replace(/</g, '&lt;').replace(/>/g, '&gt;')
      })
      .replace(/&(?!(?:amp|lt|gt|quot|#\d+|#x[0-9a-f]+);)/gi, '&amp;')
  }

  releaseContent = normalizeDetailsTags(releaseContent)
  const formattedContent = sanitizeTelegramHTML(
    convertMarkdownToTelegramHTML(releaseContent),
  )

  const releaseTitle = isAutobuild ? '滚动更新版发布' : '正式发布'
  const releaseTag = isAutobuild ? 'autobuild' : `v${version}`
  const content = `<b>🎉 <a href="${releasesUrl}/${releaseTag}">Clash Phoenix v${version}</a> ${releaseTitle}</b>\n\n${formattedContent}`

  const response = await fetch(
    `https://api.telegram.org/bot${process.env.TELEGRAM_BOT_TOKEN}/sendMessage`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        chat_id: chatId,
        text: content,
        link_preview_options: {
          is_disabled: false,
          url: `${releasesUrl}/${releaseTag}`,
          prefer_large_media: true,
        },
        parse_mode: 'HTML',
      }),
      signal: AbortSignal.timeout(30_000),
    },
  )
  if (!response.ok)
    throw new Error(`Telegram returned ${response.status}: ${await response.text()}`)
  console.log(`✅ Telegram 通知发送成功到 ${chatId}`)
}

sendTelegramNotification().catch((error) => {
  console.error('脚本执行失败:', error)
  process.exit(1)
})
