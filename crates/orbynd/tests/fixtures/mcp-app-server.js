// A dependency-free MCP server over stdio that serves one MCP App: the tool `show_widget` whose descriptor names the page
// `ui://demo/widget.html`, and that page. It speaks newline-delimited JSON-RPC 2.0 (one message per line), the shape an MCP
// stdio client such as Codex uses.
//
// Two uses: the orbyn-core test `an_mcp_app_fixture_server_serves_a_page_the_host_accepts` drives it and hands its answers to the
// host's own parsers; and a person with a real Codex sign-in registers it as an MCP server (`node <this file>`) to see the host
// bridge answer a real app (docs/architecture.md, "MCP Apps", "Trying a real Codex"). The page's own script only asks the host for what the
// bridge answers: ui/initialize and a tools/call of its own tool.
const readline = require('node:readline');

const URI = 'ui://demo/widget.html';
const PAGE = `<!doctype html><html><body><p id="out">waiting</p><script>
const send = (method, params, id) => parent.postMessage({ jsonrpc: '2.0', method, params, ...(id ? { id } : {}) }, '*');
addEventListener('message', (event) => {
  const message = event.data || {};
  if (message.id === 1) { send('ui/notifications/initialized', {}); document.getElementById('out').textContent = 'initialized'; }
  if (message.method === 'ui/notifications/tool-result') document.getElementById('out').textContent = JSON.stringify(message.params);
});
send('ui/initialize', { protocolVersion: '2025-06-18', appInfo: { name: 'demo', version: '1' }, appCapabilities: {} }, 1);
</script></body></html>`;

const TOOL = {
  name: 'show_widget',
  description: 'Shows a small widget.',
  inputSchema: { type: 'object', properties: { text: { type: 'string' } }, additionalProperties: false },
  _meta: { ui: { resourceUri: URI }, 'ui/resourceUri': URI },
};

const answer = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result }) + '\n');
const refuse = (id, code, message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, error: { code, message } }) + '\n');

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let message;
  try { message = JSON.parse(line); } catch { return; }
  const { id, method, params } = message;
  if (id === undefined) return; // a notification: nothing to answer
  switch (method) {
    case 'initialize':
      return answer(id, {
        protocolVersion: (params && params.protocolVersion) || '2025-06-18',
        capabilities: { tools: {}, resources: {} },
        serverInfo: { name: 'demo', version: '1.0.0' },
      });
    case 'ping':
      return answer(id, {});
    case 'tools/list':
      return answer(id, { tools: [TOOL] });
    case 'tools/call': {
      if (!params || params.name !== 'show_widget') return refuse(id, -32602, 'unknown tool');
      const text = String((params.arguments && params.arguments.text) || '');
      return answer(id, { content: [{ type: 'text', text: `shown: ${text}` }], structuredContent: { text } });
    }
    case 'resources/list':
      return answer(id, { resources: [{ uri: URI, name: 'widget', mimeType: 'text/html;profile=mcp-app' }] });
    case 'resources/read':
      if (!params || params.uri !== URI) return refuse(id, -32002, 'resource not found');
      return answer(id, {
        contents: [{ uri: URI, mimeType: 'text/html;profile=mcp-app', text: PAGE, _meta: { ui: { prefersBorder: true } } }],
      });
    default:
      return refuse(id, -32601, `method not found: ${method}`);
  }
});
