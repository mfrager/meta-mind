import rehypeSanitize from "rehype-sanitize";
import { Streamdown } from "streamdown";

// Model output is untrusted: sanitize runs after Streamdown's own pipeline
// and escapes embedded raw HTML (scripts, event handlers) as inert text.
// Hoisted so the plugin list identity is stable across renders.
//
// This module is `React.lazy`-loaded from the transcript view so the markdown
// engine ships in its own async chunk, not the initial entry bundle.
const replyRehypePlugins = [rehypeSanitize];

export default function ReplyMarkdown({ text }: { text: string }) {
  return (
    <Streamdown mode="static" rehypePlugins={replyRehypePlugins}>
      {text}
    </Streamdown>
  );
}
