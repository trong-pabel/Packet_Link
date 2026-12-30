import hooks from 'eslint-plugin-react-hooks';
import ts from 'typescript-eslint';

export default ts.config(...ts.configs.strict, hooks.configs.flat.recommended, {
  rules: {
    '@typescript-eslint/no-non-null-assertion': 'off',
    'no-restricted-syntax': [
      'error',
      { selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']", message: 'Untrusted text must stay text.' },
      { selector: "MemberExpression[property.name=/^(innerHTML|outerHTML|insertAdjacentHTML)$/]", message: 'Untrusted text must stay text.' },
    ],
    'no-eval': 'error',
    'no-implied-eval': 'error',
  },
}, {
  // Test-only: answers of the test host are loosely typed, and Playwright's `use` is not a React hook.
  files: ['e2e/**'],
  rules: { '@typescript-eslint/no-explicit-any': 'off', 'react-hooks/rules-of-hooks': 'off', 'no-empty-pattern': 'off', '@typescript-eslint/only-throw-error': 'off' },
});
