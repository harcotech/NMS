// Gateway WAHA tiruan: mencetak pesan yang diterima, satu baris JSON per pesan.
import http from 'node:http'

http
  .createServer((request, response) => {
    let body = ''
    request.on('data', (part) => (body += part))
    request.on('end', () => {
      if (request.url === '/api/sendText') console.log(`PESAN ${Date.now()} ${JSON.stringify(JSON.parse(body).text)}`)
      response.setHeader('content-type', 'application/json')
      response.end(JSON.stringify({ status: 'WORKING' }))
    })
  })
  .listen(3000)
