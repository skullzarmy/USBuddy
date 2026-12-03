import DefaultTheme from 'vitepress/theme';
import type { Theme } from 'vitepress';
import StickChooser from './components/StickChooser.vue';
import ModelCatalog from './components/ModelCatalog.vue';
import './custom.css';

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('StickChooser', StickChooser);
    app.component('ModelCatalog', ModelCatalog);
  },
} satisfies Theme;
