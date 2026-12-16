// Stands in for an AI agent in tests/agents.mjs: says its pid to the test that connects to its socket, prints whatever
// the test sends there, and writes what the terminal answers to a file. Usage: node agent.mjs <socket> <answers file>
import fs from 'node:fs';
import net from 'node:net';

const [socket, answers] = process.argv.slice(2);
process.stdin.setRawMode(true);
process.stdin.on('data', (d) => fs.appendFileSync(answers, d));
net.createServer((c) => {
  c.write(String(process.pid));
  c.on('data', (d) => {
    if (String(d) === 'quit') process.exit(0);
    process.stdout.write(d, () => c.write('ok'));
  });
}).listen(socket);
