import Nav from "@/components/Nav";
import Hero from "@/components/Hero";
import Problem from "@/components/Problem";
import Showcase from "@/components/Showcase";
import Features from "@/components/Features";
import ProjectDetails from "@/components/ProjectDetails";
import Footer from "@/components/Footer";

export default function Home() {
  return (
    <>
      <Nav />
      <main>
        <Hero />
        <Problem />
        <Showcase />
        <Features />
        <ProjectDetails />
      </main>
      <Footer />
    </>
  );
}
