/** @type {import('tailwindcss').Config} */
export default {
  darkMode: 'class',
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      colors: {
        canvas: {
          light: '#F6F7F9',
          dark: '#111214',
        },
        surface: {
          light: '#FFFFFF',
          dark: '#181A1F',
        },
        subtle: {
          light: '#F0F2F5',
          dark: '#1F2229',
        },
        line: {
          light: '#E4E7EC',
          dark: '#2A2D35',
        },
        ink: {
          primary: '#111827',
          secondary: '#667085',
          darkPrimary: '#F3F4F6',
          darkSecondary: '#9CA3AF',
        },
        accent: {
          DEFAULT: '#2563EB',
          dark: '#3B82F6',
        },
        ok: '#10B981',
        warn: '#F59E0B',
        danger: '#EF4444',
      },
      fontFamily: {
        sans: [
          '"Segoe UI Variable"',
          '"Segoe UI"',
          '"Microsoft YaHei UI"',
          'system-ui',
          '-apple-system',
          'sans-serif',
        ],
        mono: [
          '"Cascadia Mono"',
          '"JetBrains Mono"',
          'Consolas',
          'ui-monospace',
          'monospace',
        ],
      },
    },
  },
  plugins: [],
};
