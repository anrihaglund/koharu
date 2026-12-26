import type { Metadata } from 'next'
import localFont from 'next/font/local'

import './globals.css'
import Providers from '@/app/providers'

const notoSansCJK = localFont({
  src: './fonts/NotoSansCJK-VF.otf',
  weight: '100 900',
  variable: '--font-noto-sans-cjk',
})

export const metadata: Metadata = {
  title: 'Koharu',
}

function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode
}>) {
  return (
    <html lang='en-US' className='dark' style={{ backgroundColor: 'transparent' }}>
      <body
        className={`${notoSansCJK.variable} antialiased`}
        style={{ backgroundColor: 'transparent' }}
      >
        <Providers>{children}</Providers>
      </body>
    </html>
  )
}

export default RootLayout
