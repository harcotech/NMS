// Gateway WAHA tiruan: mencetak pesan yang diterima, satu baris JSON per pesan. Juga relay sirine tiruan.
import http from 'node:http'

http
  .createServer((request, response) => {
    let body = ''
    request.on('data', (part) => (body += part))
    request.on('end', () => {
      if (request.url === '/api/sendText') console.log(`PESAN ${Date.now()} ${JSON.stringify(JSON.parse(body).text)}`)
      response.setHeader('content-type', 'application/json')
      const { pathname, searchParams } = new URL(request.url, 'http://waha')
      if (pathname === '/relay/0') {
        const ison = searchParams.get('turn') === 'on'
        if (ison) console.log(`SIRINE ${searchParams.get('timer')}`)
        return response.end(JSON.stringify({ ison }))
      }
      response.end(JSON.stringify({ status: 'WORKING' }))
    })
  })
  .listen(3000)
