export const meta = {
  name: 'arc21-sleep',
  description: 'One agent runs sleep 40 and reports DONE',
}
const r = await agent('Run exactly this Bash command in the foreground (do not background it): sleep 40 . When it has finished, reply with the single word DONE.', {label: 'sleeper'})
return { r }
