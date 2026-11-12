import { APP_AUTHOR, APP_HOMEPAGE, APP_NAME, APP_VERSION } from './about';

export function AboutPage() {
  return <div className="grid items-start gap-6">
    <section aria-labelledby="about-heading" className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm dark:border-slate-700 dark:bg-slate-900">
      <h2 className="text-lg font-semibold" id="about-heading">{APP_NAME}</h2>
      <dl className="mt-3 grid gap-2 text-sm text-slate-600 dark:text-slate-300">
        <div className="flex gap-2"><dt className="font-medium text-slate-900 dark:text-white">Version</dt><dd>{APP_VERSION}</dd></div>
        <div className="flex gap-2"><dt className="font-medium text-slate-900 dark:text-white">Author</dt><dd>{APP_AUTHOR}</dd></div>
        <div className="flex gap-2"><dt className="font-medium text-slate-900 dark:text-white">Home page</dt><dd><a className="text-primary hover:underline" href={APP_HOMEPAGE} rel="noreferrer" target="_blank">{APP_HOMEPAGE}</a></dd></div>
      </dl>
    </section>
  </div>;
}
