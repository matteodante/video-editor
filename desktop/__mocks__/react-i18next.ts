import { vi } from 'vitest'

const actual = await vi.importActual<typeof import('react-i18next')>('react-i18next')

export const {
  I18nContext,
  I18nextProvider,
  IcuTrans,
  IcuTransWithoutContext,
  Trans,
  TransWithoutContext,
  Translation,
  composeInitialProps,
  date,
  getDefaults,
  getI18n,
  getInitialProps,
  initReactI18next,
  number,
  plural,
  select,
  selectOrdinal,
  setDefaults,
  setI18n,
  time,
  useSSR,
  withSSR,
  withTranslation,
} = actual

const identityT = (key: string) => key

export const useTranslation = () => ({ t: identityT, ready: true })
