// What counts as an AI tool's attribution in a commit or a pull request description. Commits to Tern carry the names
// of the people who made them (AGENTS.md); scripts/check-commits.mjs uses this to check them and, as the commit-msg
// hook, to remove the lines.

// How AI tools sign: names and addresses in Co-authored-by trailers and in a commit's author or committer.
const AI_NAME = new RegExp('^(' + [
  'claude( code)?( (opus|sonnet|haiku|fable)\\b.*)?', 'anthropic.*', '(openai )?codex.*', 'chatgpt.*',
  '(github )?copilot.*', 'copilot-swe-agent', 'cursor( agent)?', 'cursoragent', 'gemini( cli| code assist)?.*',
  'google-labs-jules', 'jules', 'devin.*', 'aider.*', '.*\\(aider\\)', 'windsurf.*', 'cascade', 'codeium.*',
  'amp', 'cline', 'roo( code)?', 'opencode', 'kilo( code)?',
].join('|') + ')(\\[bot\\])?$', 'i');
const AI_EMAIL = /^(noreply|no-reply|claude|codex|chatgpt)@(anthropic|openai)\.com$|@(cursor\.com|cursor\.sh|aider\.chat|codeium\.com|windsurf\.com|devin\.ai|ampcode\.com)$|^(\d+\+)?(copilot|copilot-swe-agent|claude|devin-ai-integration|google-labs-jules|gemini-code-assist|cursor)(\[bot\])?@users\.noreply\.github\.com$/i;
export const isAi = (name, email) => AI_NAME.test(name.trim()) || AI_EMAIL.test(email.trim());

const TRAILER = /^\s*co-authored-by:\s*(.*?)\s*<([^>]*)>\s*$/i;
const GENERATED = /\b(generated|created|written|made|authored)\s+(with|by|using)\s+(the\s+)?\[?(claude|anthropic|codex|chatgpt|openai|(github\s+)?copilot|cursor\s+(agent|ai)\b|(google\s+)?gemini|jules|devin|aider|windsurf|codeium|cline|opencode|an?\s+ai\b|ai\s+(agent|assistant|tool|model))/i;
/** Whether a line of a commit message or description is an AI tool's attribution. */
export function isAiLine(line) {
  const t = TRAILER.exec(line);
  if (t) return isAi(t[1], t[2]);
  return GENERATED.test(line) || /^\s*🤖/u.test(line);
}

/** The message without its AI attribution lines, and with no blank lines left at its end. */
export function strip(message) {
  const lines = message.replace(/\r\n/g, '\n').split('\n').filter((l) => !isAiLine(l));
  while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
  return lines.join('\n') + '\n';
}
