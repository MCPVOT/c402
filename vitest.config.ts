import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
    coverage: {
      provider: 'v8',
      reporter: ['text', 'lcov'],
      include: ['src/**/*.ts'],
      exclude: ['src/index.ts'],
      // Floors set just under the measured 2.3 suite (93.2 stmts / 89.2 branches /
      // 97.0 functions / 98.3 lines) so a regression fails CI instead of being
      // averaged away.
      thresholds: {
        statements: 90,
        branches: 85,
        functions: 92,
        lines: 95,
      },
    },
  },
})
